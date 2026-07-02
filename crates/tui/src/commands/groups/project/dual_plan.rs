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

/// Run `/dual-plan <task|confirm|cancel>`.
pub fn dual_plan(app: &mut App, arg: Option<&str>) -> CommandResult {
    let _ = app; // app is not mutated in the synchronous command; the UI event
    // loop handles DualPlanRun / DualPlanConfirm / DualPlanCancel.
    let arg = match arg.map(str::trim).filter(|t| !t.is_empty()) {
        Some(a) => a,
        None => return CommandResult::error(dual_plan_usage()),
    };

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
