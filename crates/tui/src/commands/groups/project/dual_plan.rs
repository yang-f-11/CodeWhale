//! `/dual-plan <task>` command.
//!
//! Forces the dual-plan pipeline for a task — it bypasses the router entirely.
//! The command itself is synchronous: it only parses the task and emits
//! [`AppAction::DualPlanRun`], which the UI event loop handles by building a
//! `DeepSeekClient`, running the pipeline, and rendering the result (stage 6
//! stops at the rendered plan + confirmation prompt; it does not enter the plan
//! executor).

use crate::tui::app::{App, AppAction};

use super::CommandResult;

/// Run `/dual-plan <task>`. Forces the dual-plan pipeline regardless of the
/// router or `mode` setting (the pipeline still honours `enabled = false`).
pub fn dual_plan(app: &mut App, arg: Option<&str>) -> CommandResult {
    let _ = app; // app is not mutated here; the UI event loop handles DualPlanRun.
    let task = match arg.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => t.to_string(),
        None => return CommandResult::error(dual_plan_usage()),
    };

    CommandResult::with_message_and_action(
        format!("Dual-plan started for: \"{task}\" — generating a dual-model verified plan…"),
        AppAction::DualPlanRun { task },
    )
}

fn dual_plan_usage() -> &'static str {
    "Usage: /dual-plan <task>\n\
     Force the dual-plan pipeline (primary + secondary → judge → finalizer) for a task.\n\
     The generated plan is shown for confirmation; it is not executed automatically."
}
