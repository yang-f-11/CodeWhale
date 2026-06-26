//! `/loop` slash command — session-local recurring prompts.

use std::time::Duration;

use crate::tui::app::{
    App, AppAction, LoopPromptDocument, LoopPromptSource, LoopScheduleMode, LoopTimerConfig,
};

use super::CommandResult;

const LOOP_USAGE: &str = "\
One active loop is allowed per session; starting a new loop replaces the old one.
Loops expire after 3d.

Usage:
  /loop <interval> <prompt>
  /loop <prompt>
  /loop
  /loop status
  /loop resume
  /loop stop

Examples:
  /loop 5s reply exactly: loop fired
  /loop 5m check whether CI passed
  /loop check CI and choose the next delay
  /loop 15m
  /loop 1h summarize open PR comments";

const LOOP_INTERVAL_EXAMPLES: &str =
    "Use an integer followed by s, m, h, or d, for example: 5s, 10m, 2h.";

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedLoopCommand {
    Usage,
    Status,
    Resume,
    Stop,
    StartFixed {
        interval: Duration,
        prompt_source: LoopPromptSource,
        prompt: String,
        config: LoopTimerConfig,
    },
    StartDynamic {
        prompt_source: LoopPromptSource,
        prompt: String,
        config: LoopTimerConfig,
    },
}

pub fn loop_timer(app: &mut App, args: Option<&str>) -> CommandResult {
    match parse_loop_command(app, args.unwrap_or("")) {
        Ok(ParsedLoopCommand::Usage) => CommandResult::message(LOOP_USAGE),
        Ok(ParsedLoopCommand::Status) => CommandResult::action(AppAction::LoopStatus),
        Ok(ParsedLoopCommand::Stop) => CommandResult::action(AppAction::LoopStop),
        Ok(ParsedLoopCommand::StartFixed {
            interval,
            prompt_source,
            prompt,
            config,
        }) => CommandResult::action(AppAction::LoopStart {
            interval,
            prompt_source,
            prompt,
            config,
        }),
        Ok(ParsedLoopCommand::StartDynamic {
            prompt_source,
            prompt,
            config,
        }) => CommandResult::action(AppAction::LoopStartDynamic {
            prompt_source,
            prompt,
            config,
        }),
        Ok(ParsedLoopCommand::Resume) => CommandResult::action(AppAction::LoopResume),
        Err(message) => CommandResult::error(format!("{message}\n\n{LOOP_USAGE}")),
    }
}

fn parse_loop_command(app: &App, raw: &str) -> Result<ParsedLoopCommand, String> {
    parse_loop_command_with_sources(raw, || {
        app.find_loop_md_source()
            .map(|source| App::read_loop_prompt_source(&source).map(|document| (source, document)))
            .transpose()
    })
}

fn parse_loop_command_with_sources<F>(
    raw: &str,
    mut loop_md: F,
) -> Result<ParsedLoopCommand, String>
where
    F: FnMut() -> Result<Option<(LoopPromptSource, LoopPromptDocument)>, String>,
{
    let raw = raw.trim();
    if raw.is_empty() {
        if let Some((prompt_source, document)) = loop_md()? {
            return parsed_loop_start_from_document(prompt_source, document, None);
        }
        return Ok(ParsedLoopCommand::Usage);
    }

    if raw.eq_ignore_ascii_case("status") || raw.eq_ignore_ascii_case("list") {
        return Ok(ParsedLoopCommand::Status);
    }
    if raw.eq_ignore_ascii_case("resume") {
        return Ok(ParsedLoopCommand::Resume);
    }
    if matches!(raw.to_ascii_lowercase().as_str(), "stop" | "cancel" | "off") {
        return Ok(ParsedLoopCommand::Stop);
    }

    let mut parts = raw.splitn(2, char::is_whitespace);
    let interval_raw = parts.next().unwrap_or_default();
    let prompt = parts.next().unwrap_or_default().trim();

    match parse_loop_interval(interval_raw) {
        Ok(interval) => {
            if prompt.is_empty() {
                let Some((prompt_source, document)) = loop_md()? else {
                    return Err("Loop prompt cannot be empty.".to_string());
                };
                return Ok(ParsedLoopCommand::StartFixed {
                    interval,
                    prompt_source,
                    prompt: document.prompt,
                    config: document.config,
                });
            }
            Ok(ParsedLoopCommand::StartFixed {
                interval,
                prompt_source: LoopPromptSource::Command,
                prompt: prompt.to_string(),
                config: LoopTimerConfig::fixed_default(interval),
            })
        }
        Err(err) if looks_like_interval_token(interval_raw) => Err(err),
        Err(_) => Ok(ParsedLoopCommand::StartDynamic {
            prompt_source: LoopPromptSource::Command,
            prompt: raw.to_string(),
            config: LoopTimerConfig::dynamic_default(),
        }),
    }
}

fn parsed_loop_start_from_document(
    prompt_source: LoopPromptSource,
    document: LoopPromptDocument,
    interval_override: Option<Duration>,
) -> Result<ParsedLoopCommand, String> {
    if let Some(interval) = interval_override {
        return Ok(ParsedLoopCommand::StartFixed {
            interval,
            prompt_source,
            prompt: document.prompt,
            config: document.config,
        });
    }

    match document.config.mode {
        LoopScheduleMode::Fixed => {
            let Some(interval) = document.config.interval else {
                return Err(
                    "loop.md mode is fixed, but interval is missing. Add interval or run /loop <interval>."
                        .to_string(),
                );
            };
            Ok(ParsedLoopCommand::StartFixed {
                interval,
                prompt_source,
                prompt: document.prompt,
                config: document.config,
            })
        }
        LoopScheduleMode::Dynamic => Ok(ParsedLoopCommand::StartDynamic {
            prompt_source,
            prompt: document.prompt,
            config: document.config,
        }),
    }
}

fn parse_loop_interval(raw: &str) -> Result<Duration, String> {
    let trimmed = raw.trim();
    if trimmed.len() < 2 {
        return Err(invalid_loop_interval(
            "use an integer followed by s, m, h, or d.",
        ));
    }

    let (number, unit) = trimmed.split_at(trimmed.len() - 1);
    let value = number.parse::<u64>().map_err(|_| {
        if number.contains('.') {
            invalid_loop_interval("fractional values are not supported.")
        } else {
            invalid_loop_interval("use an integer followed by s, m, h, or d.")
        }
    })?;
    if value == 0 {
        return Err(invalid_loop_interval("minimum is 5s."));
    }

    let multiplier = match unit {
        "s" | "S" => 1,
        "m" | "M" => 60,
        "h" | "H" => 60 * 60,
        "d" | "D" => 24 * 60 * 60,
        _ => {
            return Err(invalid_loop_interval(
                "use an integer followed by s, m, h, or d.",
            ));
        }
    };
    let seconds = value
        .checked_mul(multiplier)
        .ok_or_else(|| invalid_loop_interval("interval is too large."))?;
    let interval = Duration::from_secs(seconds);
    if interval < App::LOOP_MIN_INTERVAL {
        return Err(invalid_loop_interval("minimum is 5s."));
    }
    if interval >= App::LOOP_EXPIRATION {
        return Err(invalid_loop_interval(
            "loop interval must be shorter than 3d.",
        ));
    }
    Ok(interval)
}

fn invalid_loop_interval(reason: &str) -> String {
    format!("Invalid loop interval: {reason}\n{LOOP_INTERVAL_EXAMPLES}")
}

fn looks_like_interval_token(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some(first) = trimmed.chars().next() else {
        return false;
    };
    if trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        return true;
    }
    if first.is_ascii_digit()
        && (trimmed.contains('.') || trimmed.chars().any(|ch| ch.is_ascii_alphabetic()))
    {
        return true;
    }
    let Some(unit) = trimmed.chars().last() else {
        return false;
    };
    unit.is_ascii_alphabetic()
        && trimmed[..trimmed.len() - unit.len_utf8()]
            .chars()
            .all(|ch| ch.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(prompt: &str) -> LoopPromptDocument {
        LoopPromptDocument {
            prompt: prompt.to_string(),
            config: LoopTimerConfig::dynamic_default(),
        }
    }

    #[test]
    fn parses_start_status_stop_and_usage() {
        assert_eq!(
            parse_loop_command_with_sources("", || Ok(None)).unwrap(),
            ParsedLoopCommand::Usage
        );
        assert!(LOOP_USAGE.contains("One active loop"));
        assert!(LOOP_USAGE.contains("expire after 3d"));
        assert_eq!(
            parse_loop_command_with_sources("status", || Ok(None)).unwrap(),
            ParsedLoopCommand::Status
        );
        assert_eq!(
            parse_loop_command_with_sources("resume", || Ok(None)).unwrap(),
            ParsedLoopCommand::Resume
        );
        assert_eq!(
            parse_loop_command_with_sources("stop", || Ok(None)).unwrap(),
            ParsedLoopCommand::Stop
        );

        let parsed = parse_loop_command_with_sources("5m check CI status", || Ok(None)).unwrap();
        match parsed {
            ParsedLoopCommand::StartFixed {
                interval,
                prompt_source: LoopPromptSource::Command,
                prompt,
                config,
            } => {
                assert_eq!(interval, Duration::from_secs(300));
                assert_eq!(prompt, "check CI status");
                assert_eq!(config.mode, LoopScheduleMode::Fixed);
            }
            other => panic!("unexpected parse result: {other:?}"),
        }

        let parsed = parse_loop_command_with_sources("5s quick check", || Ok(None)).unwrap();
        match parsed {
            ParsedLoopCommand::StartFixed {
                interval, prompt, ..
            } => {
                assert_eq!(interval, Duration::from_secs(5));
                assert_eq!(prompt, "quick check");
            }
            other => panic!("unexpected parse result: {other:?}"),
        }
    }

    #[test]
    fn preserves_prompt_text_after_interval() {
        let parsed = parse_loop_command_with_sources("5m /task list", || Ok(None)).unwrap();
        match parsed {
            ParsedLoopCommand::StartFixed {
                interval,
                prompt_source: LoopPromptSource::Command,
                prompt,
                ..
            } => {
                assert_eq!(interval, Duration::from_secs(300));
                assert_eq!(prompt, "/task list");
            }
            other => panic!("unexpected parse result: {other:?}"),
        }
    }

    #[test]
    fn rejects_invalid_intervals_and_empty_prompt() {
        let too_short = parse_loop_command_with_sources("4s check", || Ok(None)).unwrap_err();
        assert!(too_short.contains("Invalid loop interval: minimum is 5s."));
        assert!(too_short.contains("for example: 5s, 10m, 2h."));

        let fractional = parse_loop_command_with_sources("3.5m check", || Ok(None)).unwrap_err();
        assert!(fractional.contains("fractional values are not supported"));
        assert!(fractional.contains("for example: 5s, 10m, 2h."));

        let unknown_unit = parse_loop_command_with_sources("5min check", || Ok(None)).unwrap_err();
        assert!(unknown_unit.contains("Invalid loop interval"));
        assert!(unknown_unit.contains("for example: 5s, 10m, 2h."));

        assert!(parse_loop_command_with_sources("0m check", || Ok(None)).is_err());
        assert!(parse_loop_command_with_sources("5m", || Ok(None)).is_err());
    }

    #[test]
    fn rejects_interval_at_or_beyond_expiry_and_overflow() {
        let expiry = parse_loop_command_with_sources("3d check", || Ok(None)).unwrap_err();
        assert!(expiry.contains("loop interval must be shorter than 3d"));
        assert!(expiry.contains("for example: 5s, 10m, 2h."));

        assert!(parse_loop_command_with_sources("4d check", || Ok(None)).is_err());
        assert!(
            parse_loop_command_with_sources("18446744073709551615d check", || Ok(None)).is_err()
        );
    }

    #[test]
    fn parses_dynamic_command_prompt() {
        let parsed = parse_loop_command_with_sources("check CI and choose delay", || Ok(None))
            .expect("parse dynamic");
        match parsed {
            ParsedLoopCommand::StartDynamic {
                prompt_source: LoopPromptSource::Command,
                prompt,
                config,
            } => {
                assert_eq!(prompt, "check CI and choose delay");
                assert_eq!(config.mode, LoopScheduleMode::Dynamic);
            }
            other => panic!("unexpected parse result: {other:?}"),
        }
    }

    #[test]
    fn empty_loop_and_interval_only_use_loop_md_when_available() {
        let source = LoopPromptSource::ProjectLoopMd("project/.codewhale/loop.md".into());
        let parsed =
            parse_loop_command_with_sources("", || Ok(Some((source.clone(), doc("from md")))))
                .expect("parse loop.md");
        match parsed {
            ParsedLoopCommand::StartDynamic {
                prompt_source,
                prompt,
                ..
            } => {
                assert_eq!(prompt_source, source);
                assert_eq!(prompt, "from md");
            }
            other => panic!("unexpected parse result: {other:?}"),
        }

        let parsed =
            parse_loop_command_with_sources("15m", || Ok(Some((source.clone(), doc("from md")))))
                .expect("parse fixed loop.md");
        match parsed {
            ParsedLoopCommand::StartFixed {
                interval,
                prompt_source,
                prompt,
                config,
            } => {
                assert_eq!(interval, Duration::from_secs(900));
                assert_eq!(prompt_source, source);
                assert_eq!(prompt, "from md");
                assert_eq!(config.mode, LoopScheduleMode::Dynamic);
            }
            other => panic!("unexpected parse result: {other:?}"),
        }
    }

    #[test]
    fn empty_loop_honors_fixed_loop_md_frontmatter() {
        let source = LoopPromptSource::ProjectLoopMd("project/.codewhale/loop.md".into());
        let mut document = doc("from md");
        document.config.mode = LoopScheduleMode::Fixed;
        document.config.interval = Some(Duration::from_secs(600));

        let parsed =
            parse_loop_command_with_sources("", || Ok(Some((source.clone(), document.clone()))))
                .expect("parse fixed loop.md");
        match parsed {
            ParsedLoopCommand::StartFixed {
                interval, prompt, ..
            } => {
                assert_eq!(interval, Duration::from_secs(600));
                assert_eq!(prompt, "from md");
            }
            other => panic!("unexpected parse result: {other:?}"),
        }
    }
}
