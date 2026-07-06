//! `/dual-plan models` subcommand — show or update stage model assignments.
//!
//! Formats:
//! - `/dual-plan models` — show current primary/secondary/judge/finalizer
//! - `/dual-plan models <primary> <secondary>` — set primary and secondary
//! - `/dual-plan models <primary> <secondary> --judge <m> --finalizer <m>` — set all 4
//! - `/dual-plan models --primary <m> --secondary <m> --judge <m> --finalizer <m>` — partial
//! - Add `--save` to persist to config.toml

use crate::tui::app::{AppAction, DualPlanModelUpdate};

use super::CommandResult;

/// Parse the `models` subcommand arguments (already stripped of "models " prefix).
pub fn models_action(rest: &str) -> CommandResult {
    let trimmed = rest.trim();

    // No args → show current models.
    if trimmed.is_empty() {
        return CommandResult::action(AppAction::DualPlanModels {
            update: DualPlanModelUpdate {
                show: true,
                ..Default::default()
            },
        });
    }

    let (args, save) = strip_save_flag(trimmed);
    let tokens: Vec<String> = args
        .split_whitespace()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    let token_refs: Vec<&str> = tokens.iter().map(|s| s.as_str()).collect();

    if token_refs.is_empty() {
        return CommandResult::action(AppAction::DualPlanModels {
            update: DualPlanModelUpdate {
                show: true,
                ..Default::default()
            },
        });
    }

    // Parse positional args and flags.
    let mut primary: Option<String> = None;
    let mut secondary: Option<String> = None;
    let mut judge: Option<String> = None;
    let mut finalizer: Option<String> = None;
    // --- Validation helpers (lambdas kept close to usage).
    // Reject model names that look like flags.
    let is_valid_model = |s: &str| -> bool { !s.is_empty() && !s.starts_with("--") };

    let mut i = 0;

    while i < token_refs.len() {
        match token_refs[i] {
            "--primary" => {
                i += 1;
                primary = next_model_token(&token_refs, &mut i, "--primary");
            }
            "--secondary" => {
                i += 1;
                secondary = next_model_token(&token_refs, &mut i, "--secondary");
            }
            "--judge" => {
                i += 1;
                judge = next_model_token(&token_refs, &mut i, "--judge");
            }
            "--finalizer" => {
                i += 1;
                finalizer = next_model_token(&token_refs, &mut i, "--finalizer");
            }
            _ => {
                // Positional: first non-flag = primary, second = secondary.
                if primary.is_none() {
                    primary = non_empty(token_refs[i].to_string());
                } else if secondary.is_none() {
                    secondary = non_empty(token_refs[i].to_string());
                } else {
                    return CommandResult::error(format!(
                        "unexpected extra argument: {}",
                        token_refs[i]
                    ));
                }
                i += 1;
            }
        }
    }

    // Check for invalid model names (empty or flag-like).
    for (field, val) in [
        ("primary", &primary),
        ("secondary", &secondary),
        ("judge", &judge),
        ("finalizer", &finalizer),
    ] {
        if let Some(m) = val {
            if !is_valid_model(m) {
                return CommandResult::error(format!(
                    "Invalid model name for {}: {:?}. Model names must be non-empty and \
                     may not start with '--'.",
                    field, m
                ));
            }
        }
    }

    let has_any_update =
        primary.is_some() || secondary.is_some() || judge.is_some() || finalizer.is_some();
    if !has_any_update {
        return CommandResult::error(
            "no model names provided. Usage: /dual-plan models <primary> <secondary> [--judge <m>] [--finalizer <m>]",
        );
    }

    CommandResult::action(AppAction::DualPlanModels {
        update: DualPlanModelUpdate {
            primary,
            secondary,
            judge,
            finalizer,
            save,
            ..Default::default()
        },
    })
}

/// Remove `--save` from the arg string and return (owned rest, has_save).
fn strip_save_flag(args: &str) -> (String, bool) {
    let s = args.trim();
    // Try suffix patterns.
    if let Some(rest) = s.strip_suffix("--save") {
        return (rest.trim().to_string(), true);
    }
    if let Some(rest) = s.strip_suffix(" --save") {
        return (rest.trim().to_string(), true);
    }
    // --save in the middle.
    let without = s.replace(" --save ", " ");
    if without != s {
        return (without, true);
    }
    (s.to_string(), false)
}

/// Read the next token as a model name; returns empty string if missing.
fn next_model_token(tokens: &[&str], i: &mut usize, _flag: &str) -> Option<String> {
    if *i < tokens.len() {
        let v = non_empty(tokens[*i].to_string());
        *i += 1;
        if v.is_none() {
            return Some(String::new()); // will be caught by validation
        }
        return v;
    }
    // No token after flag — return empty string for validation to catch.
    Some(String::new())
}

/// Return None if empty or whitespace-only.
fn non_empty(s: String) -> Option<String> {
    let trimmed = s.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract(action: AppAction) -> DualPlanModelUpdate {
        match action {
            AppAction::DualPlanModels { update } => update,
            other => panic!("expected DualPlanModels, got {other:?}"),
        }
    }

    #[test]
    fn models_no_args_shows_current() {
        let result = models_action("");
        assert!(!result.is_error);
        let u = extract(result.action.unwrap());
        assert!(u.show);
        assert!(u.primary.is_none());
    }

    #[test]
    fn models_positional_sets_primary_secondary() {
        let result = models_action("deepseek-v4-flash deepseek-v4-pro");
        assert!(!result.is_error);
        let u = extract(result.action.unwrap());
        assert_eq!(u.primary.as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(u.secondary.as_deref(), Some("deepseek-v4-pro"));
        assert!(u.judge.is_none());
        assert!(u.finalizer.is_none());
        assert!(!u.save);
    }

    #[test]
    fn models_positional_with_save() {
        let result = models_action("deepseek-v4-flash deepseek-v4-pro --save");
        assert!(!result.is_error);
        let u = extract(result.action.unwrap());
        assert!(u.save);
        assert_eq!(u.primary.as_deref(), Some("deepseek-v4-flash"));
    }

    #[test]
    fn models_flag_full_set() {
        let result = models_action(
            "--primary deepseek-v4-flash --secondary deepseek-v4-pro \
             --judge deepseek-v4-pro --finalizer deepseek-v4-flash",
        );
        assert!(!result.is_error);
        let u = extract(result.action.unwrap());
        assert_eq!(u.primary.as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(u.secondary.as_deref(), Some("deepseek-v4-pro"));
        assert_eq!(u.judge.as_deref(), Some("deepseek-v4-pro"));
        assert_eq!(u.finalizer.as_deref(), Some("deepseek-v4-flash"));
    }

    #[test]
    fn models_partial_flag_only_primary() {
        let result = models_action("--primary deepseek-v4-pro");
        assert!(!result.is_error);
        let u = extract(result.action.unwrap());
        assert_eq!(u.primary.as_deref(), Some("deepseek-v4-pro"));
        assert!(u.secondary.is_none());
    }

    #[test]
    fn models_mixed_positional_and_flag() {
        let result =
            models_action("deepseek-v4-flash deepseek-v4-pro --judge deepseek-v4-pro --save");
        assert!(!result.is_error);
        let u = extract(result.action.unwrap());
        assert_eq!(u.primary.as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(u.secondary.as_deref(), Some("deepseek-v4-pro"));
        assert_eq!(u.judge.as_deref(), Some("deepseek-v4-pro"));
        assert!(u.save);
    }

    #[test]
    fn models_no_model_name_is_error() {
        let result = models_action("--primary --secondary");
        assert!(result.is_error);
        let msg = result.message.unwrap_or_default();
        assert!(
            msg.contains("Invalid model name") || msg.contains("no model names provided"),
            "msg: {msg}"
        );
    }

    #[test]
    fn models_show_maintains_error_free() {
        for input in ["", "   ", "   --save"] {
            let result = models_action(input);
            assert!(!result.is_error, "input={input:?}");
            let u = extract(result.action.unwrap());
            assert!(u.show, "input={input:?}");
        }
    }

    #[test]
    fn models_strips_whitespace_from_models() {
        let result = models_action("  deepseek-v4-pro   deepseek-v4-flash  ");
        assert!(!result.is_error);
        let u = extract(result.action.unwrap());
        assert_eq!(u.primary.as_deref(), Some("deepseek-v4-pro"));
        assert_eq!(u.secondary.as_deref(), Some("deepseek-v4-flash"));
    }
}
