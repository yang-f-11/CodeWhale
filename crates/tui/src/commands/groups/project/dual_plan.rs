//! `/dual-plan` command.
//!
//! `/dual-plan <task>` forces the dual-plan pipeline for a task — it bypasses
//! the router entirely. The command itself is synchronous: it parses the task
//! and emits [`AppAction::DualPlanRun`], which the UI event loop handles by
//! building a `DeepSeekClient`, running the pipeline, rendering the result, and
//! stashing it as a pending plan.
//!
//! `/dual-plan confirm` injects the pending plan into the engine's `plan_state`
//! and switches to `AppMode::Plan` so the existing plan executor runs it.
//! `/dual-plan cancel` discards the pending plan without executing.

use crate::tui::app::{App, AppAction};

use super::CommandResult;
use super::dual_plan_models::models_action;

/// Run `/dual-plan <task|confirm|cancel>`.
pub fn dual_plan(app: &mut App, arg: Option<&str>) -> CommandResult {
    let _ = app; // app is not mutated in the synchronous command; the UI event
    // loop handles DualPlanRun / DualPlanConfirm / DualPlanCancel.
    dual_plan_action(arg)
}

/// Pure decision logic for `/dual-plan`, extracted so it can be unit-tested
/// without constructing a full `App`. The `app` parameter is unused at this
/// layer; the UI event loop consumes the returned [`AppAction`].
fn dual_plan_action(arg: Option<&str>) -> CommandResult {
    let arg = match arg.map(str::trim).filter(|t| !t.is_empty()) {
        Some(a) => a,
        None => return CommandResult::error(dual_plan_usage()),
    };

    // /dual-plan models [args...]
    if let Some(models_arg) = arg.strip_prefix("models") {
        let rest = models_arg.trim().to_string();
        return models_action(&rest);
    }

    match arg {
        "confirm" | "yes" | "y" => CommandResult::action(AppAction::DualPlanConfirm),
        "cancel" | "no" | "n" => CommandResult::action(AppAction::DualPlanCancel),
        task => CommandResult::with_message_and_action(
            format!("Dual-plan started for: \"{task}\" — generating a dual-model verified plan…"),
            AppAction::DualPlanRun {
                task: task.to_string(),
            },
        ),
    }
}

fn dual_plan_usage() -> &'static str {
    "Usage: /dual-plan <task>\n\
     Force the dual-plan pipeline (primary + secondary → judge → finalizer) for a task.\n\
     The generated plan is shown for confirmation; it is not executed automatically.\n\n\
     /dual-plan confirm  — inject the pending plan and switch to Plan mode\n\
     /dual-plan cancel   — discard the pending plan without executing"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `/dual-plan <task>` forces the pipeline (bypasses the router) and emits
    /// `DualPlanRun`. Acceptance case 3.
    #[test]
    fn task_arg_forces_dual_plan_run() {
        let result = dual_plan_action(Some("改造 CodeWhale，加入双模型验证模式"));
        assert!(result.action.is_some());
        match result.action {
            Some(AppAction::DualPlanRun { task }) => {
                assert_eq!(task, "改造 CodeWhale，加入双模型验证模式");
            }
            other => panic!("expected DualPlanRun, got {other:?}"),
        }
        assert!(!result.is_error);
    }

    /// `/dual-plan confirm` (and y/yes aliases) emit `DualPlanConfirm`.
    /// Acceptance case 5.
    #[test]
    fn confirm_emits_dual_plan_confirm() {
        for arg in ["confirm", "yes", "y"] {
            let result = dual_plan_action(Some(arg));
            assert_eq!(result.action, Some(AppAction::DualPlanConfirm), "arg={arg}");
            assert!(!result.is_error, "arg={arg}");
        }
    }

    /// `/dual-plan cancel` (and n/no aliases) emit `DualPlanCancel`.
    /// Acceptance case 4.
    #[test]
    fn cancel_emits_dual_plan_cancel() {
        for arg in ["cancel", "no", "n"] {
            let result = dual_plan_action(Some(arg));
            assert_eq!(result.action, Some(AppAction::DualPlanCancel), "arg={arg}");
            assert!(!result.is_error, "arg={arg}");
        }
    }

    /// No argument → usage error, no action.
    #[test]
    fn no_arg_is_usage_error() {
        let result = dual_plan_action(None);
        assert!(result.is_error);
        assert!(result.action.is_none());
        assert!(result.message.unwrap_or_default().contains("Usage"));
    }

    /// Empty/whitespace argument → usage error.
    #[test]
    fn empty_arg_is_usage_error() {
        let result = dual_plan_action(Some("   "));
        assert!(result.is_error);
    }

    /// A task that happens to look like a confirm keyword is still treated as
    /// the keyword (confirm/cancel are reserved).
    #[test]
    fn reserved_words_take_precedence_over_task() {
        // "confirm" is the keyword, not a task named "confirm".
        let result = dual_plan_action(Some("confirm"));
        assert_eq!(result.action, Some(AppAction::DualPlanConfirm));
    }
}
