//! `/fusion` slash command — session-local OpenRouter Fusion controls.

use crate::config::{ApiProvider, OpenRouterFusionConfig};
use crate::tui::app::{App, AppAction, OpenRouterFusionOverride};

use super::CommandResult;

const FUSION_USAGE: &str = "\
OpenRouter Fusion is session-local; it does not edit config files.

Usage:
  /fusion high
  /fusion budget
  /fusion panel <model1> ... <model8>
  /fusion judge <model>
  /fusion off
  /fusion clear
  /fusion status";

pub fn fusion(app: &mut App, args: Option<&str>) -> CommandResult {
    let raw = args.unwrap_or("").trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("help") {
        return CommandResult::message(FUSION_USAGE);
    }

    let mut parts = raw.split_whitespace();
    let command = parts.next().unwrap_or_default().to_ascii_lowercase();
    match command.as_str() {
        "high" => set_fusion(
            app,
            OpenRouterFusionConfig::preset("general-high"),
            "Fusion preset: general-high",
        ),
        "budget" => set_fusion(
            app,
            OpenRouterFusionConfig::preset("general-budget"),
            "Fusion preset: general-budget",
        ),
        "off" | "disable" => {
            app.openrouter_fusion_override = Some(OpenRouterFusionOverride::Disabled);
            CommandResult::with_message_and_action(
                fusion_provider_note(app, "Fusion disabled for this session."),
                AppAction::OpenRouterFusionChanged,
            )
        }
        "clear" | "reset" => {
            app.openrouter_fusion_override = None;
            CommandResult::with_message_and_action(
                fusion_provider_note(app, "Fusion override cleared; using config default."),
                AppAction::OpenRouterFusionChanged,
            )
        }
        "status" => CommandResult::message(fusion_status(app)),
        "panel" => {
            let models = parts.map(str::to_string).collect::<Vec<_>>();
            if models.is_empty() || models.len() > 8 {
                return CommandResult::error("Usage: /fusion panel <model1> ... <model8>");
            }
            if models.iter().any(|model| model.trim().is_empty()) {
                return CommandResult::error("Fusion panel models cannot be empty.");
            }
            set_fusion(
                app,
                OpenRouterFusionConfig::with_panel(models),
                "Fusion panel updated.",
            )
        }
        "judge" => {
            let Some(model) = parts.next() else {
                return CommandResult::error("Usage: /fusion judge <model>");
            };
            if parts.next().is_some() {
                return CommandResult::error("Usage: /fusion judge <model>");
            }
            let mut config = current_enabled_config(app);
            config.enabled = Some(true);
            config.judge_model = Some(model.to_string());
            set_fusion(app, config, "Fusion judge model updated.")
        }
        _ => CommandResult::error(format!(
            "Unknown /fusion command: {command}\n\n{FUSION_USAGE}"
        )),
    }
}

fn set_fusion(app: &mut App, config: OpenRouterFusionConfig, message: &str) -> CommandResult {
    app.openrouter_fusion_override = Some(OpenRouterFusionOverride::Enabled(config));
    CommandResult::with_message_and_action(
        fusion_provider_note(app, message),
        AppAction::OpenRouterFusionChanged,
    )
}

fn current_enabled_config(app: &App) -> OpenRouterFusionConfig {
    match &app.openrouter_fusion_override {
        Some(OpenRouterFusionOverride::Enabled(config)) => config.clone(),
        _ => app.openrouter_fusion_base.clone().unwrap_or_default(),
    }
}

fn effective_status_config(app: &App) -> Option<OpenRouterFusionConfig> {
    match &app.openrouter_fusion_override {
        Some(OpenRouterFusionOverride::Disabled) => Some(OpenRouterFusionConfig::disabled()),
        Some(OpenRouterFusionOverride::Enabled(config)) => Some(config.clone()),
        None => app.openrouter_fusion_base.clone(),
    }
}

fn fusion_status(app: &App) -> String {
    let source = match &app.openrouter_fusion_override {
        Some(OpenRouterFusionOverride::Disabled) => "session override: off",
        Some(OpenRouterFusionOverride::Enabled(_)) => "session override",
        None => "config default",
    };
    let active = if app.api_provider == ApiProvider::Openrouter {
        "active"
    } else {
        "inactive until /provider openrouter"
    };
    let mut lines = vec![format!("OpenRouter Fusion: {source} ({active})")];
    match effective_status_config(app) {
        Some(config) if config.enabled() => {
            if let Some(preset) = config.preset.as_deref() {
                lines.push(format!("preset: {preset}"));
            }
            if let Some(models) = config.analysis_models.as_ref() {
                lines.push(format!("panel: {}", models.join(", ")));
            }
            if let Some(model) = config.judge_model.as_deref() {
                lines.push(format!("judge: {model}"));
            }
            if let Some(max_tool_calls) = config.max_tool_calls {
                lines.push(format!("max_tool_calls: {max_tool_calls}"));
            }
        }
        Some(_) => lines.push("enabled: false".to_string()),
        None => lines.push("no Fusion config set".to_string()),
    }
    lines.join("\n")
}

fn fusion_provider_note(app: &App, message: &str) -> String {
    if app.api_provider == ApiProvider::Openrouter {
        message.to_string()
    } else {
        format!("{message} It will be inactive until /provider openrouter.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::tui::app::TuiOptions;
    use std::path::PathBuf;

    fn test_app() -> App {
        App::new(
            TuiOptions {
                model: "test-model".to_string(),
                workspace: PathBuf::from("."),
                config_path: None,
                config_profile: None,
                allow_shell: false,
                use_alt_screen: true,
                use_mouse_capture: false,
                use_bracketed_paste: true,
                max_subagents: 1,
                skills_dir: PathBuf::from("."),
                memory_path: PathBuf::from("memory.md"),
                notes_path: PathBuf::from("notes.txt"),
                mcp_config_path: PathBuf::from("mcp.json"),
                use_memory: false,
                start_in_agent_mode: true,
                skip_onboarding: false,
                yolo: false,
                resume_session_id: None,
                initial_input: None,
            },
            &Config::default(),
        )
    }

    #[test]
    fn fusion_help_is_short() {
        let mut app = test_app();
        let result = fusion(&mut app, None);
        assert!(result.message.unwrap().contains("/fusion high"));
        assert!(result.action.is_none());
    }

    #[test]
    fn fusion_high_sets_session_override() {
        let mut app = test_app();
        let result = fusion(&mut app, Some("high"));
        assert!(matches!(
            result.action,
            Some(AppAction::OpenRouterFusionChanged)
        ));
        assert!(matches!(
            app.openrouter_fusion_override,
            Some(OpenRouterFusionOverride::Enabled(OpenRouterFusionConfig {
                preset: Some(ref preset),
                ..
            })) if preset == "general-high"
        ));
    }

    #[test]
    fn fusion_panel_rejects_more_than_eight_models() {
        let mut app = test_app();
        let result = fusion(&mut app, Some("panel a b c d e f g h i"));
        assert!(result.is_error);
    }

    #[test]
    fn fusion_off_and_clear_are_session_only() {
        let mut app = test_app();
        let result = fusion(&mut app, Some("off"));
        assert!(matches!(
            result.action,
            Some(AppAction::OpenRouterFusionChanged)
        ));
        assert!(matches!(
            app.openrouter_fusion_override,
            Some(OpenRouterFusionOverride::Disabled)
        ));

        let result = fusion(&mut app, Some("clear"));
        assert!(matches!(
            result.action,
            Some(AppAction::OpenRouterFusionChanged)
        ));
        assert!(app.openrouter_fusion_override.is_none());
    }
}
