//! Dual-Plan Auto MVP — plan adapter.
//!
//! Converts a [`FinalExecutionPlan`] into CodeWhale's existing
//! [`UpdatePlanArgs`], which is the only sanctioned write path into
//! [`PlanState`] (via `PlanState::update`). The adapter only does *format
//! conversion* — it never re-plans, never executes tools, and never writes
//! files.
//!
//! Because [`PlanItemArg`] only carries a single `step` string plus a status,
//! each [`TodoStep`]'s structured fields (objective, acceptance, risk,
//! confirmation flag, target files, validation commands) are flattened into
//! that step text so the plan executor and the user can still see them. This is
//! the first-version trade-off agreed for the MVP; `PlanItemArg` is not
//! extended and `plan.rs` core structures are not rewritten.

use crate::tools::plan::{PlanItemArg, StepStatus, UpdatePlanArgs};

use super::schemas::{ExecutionPolicy, FinalExecutionPlan, RiskLevel, TodoStep};

/// Adapt a [`FinalExecutionPlan`] into an [`UpdatePlanArgs`] ready for
/// `PlanState::update`.
///
/// Field mapping:
/// - `goal` → `title`
/// - `summary` → `objective`
/// - `todolist` → `plan` (each `TodoStep` flattened into a `PlanItemArg.step`
///   string, status forced to `Pending`)
/// - every `TodoStep.target_files` → merged into `critical_files`
/// - every `TodoStep.validation_commands` → merged into `verification_plan`
/// - `ExecutionPolicy` → `constraints` (stop_on_error, confirmation policy)
/// - high-risk steps that lack `requires_confirmation` are *corrected* to
///   require confirmation before injection (safety rule).
#[must_use]
pub fn to_update_plan_args(plan: &FinalExecutionPlan) -> UpdatePlanArgs {
    let mut critical_files: Vec<String> = Vec::new();
    let mut validation_lines: Vec<String> = Vec::new();
    let mut plan_items: Vec<PlanItemArg> = Vec::with_capacity(plan.todolist.len());

    for step in &plan.todolist {
        // Safety correction: a high-risk step must require confirmation.
        let effective = ensure_high_risk_confirmation(step);
        plan_items.push(PlanItemArg {
            step: flatten_step(&effective),
            status: StepStatus::Pending,
        });
        critical_files.extend(effective.target_files.iter().cloned());
        validation_lines.extend(effective.validation_commands.iter().cloned());
    }

    let constraints = build_constraints(&plan.execution_policy);

    UpdatePlanArgs {
        title: Some(plan.goal.clone()),
        objective: Some(plan.summary.clone()),
        context_summary: None,
        explanation: Some(format!(
            "由 dual-plan 双模型验证流程生成（primary + secondary → judge → finalizer）。共 {} 个步骤。",
            plan.todolist.len()
        )),
        sources_used: Vec::new(),
        critical_files: dedup_strings(critical_files),
        constraints,
        recommended_approach: Some(plan.summary.clone()),
        verification_plan: if validation_lines.is_empty() {
            None
        } else {
            Some(validation_lines.join("\n"))
        },
        risks_and_unknowns: Some(collect_risks(plan)),
        handoff_packet: None,
        plan: plan_items,
    }
}

/// If a high-risk step does not require confirmation, return a copy with
/// `requires_confirmation = true`. Otherwise return the step unchanged.
fn ensure_high_risk_confirmation(step: &TodoStep) -> TodoStep {
    if step.risk == RiskLevel::High && !step.requires_confirmation {
        let mut fixed = step.clone();
        fixed.requires_confirmation = true;
        fixed
    } else {
        step.clone()
    }
}

/// Flatten a [`TodoStep`] into a single human-readable `step` string that
/// preserves objective, acceptance, risk, confirmation flag, target files, and
/// validation commands.
fn flatten_step(step: &TodoStep) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!("[{}] {}", step.id, step.title));
    parts.push(format!("目标：{}", step.objective));
    parts.push(format!("验收：{}", step.acceptance));

    let risk_label = match step.risk {
        RiskLevel::High => "高",
        RiskLevel::Medium => "中",
        RiskLevel::Low => "低",
    };
    let confirm = if step.requires_confirmation {
        " [需确认]"
    } else {
        ""
    };
    parts.push(format!("风险：{risk_label}{confirm}"));

    if !step.target_files.is_empty() {
        parts.push(format!("目标文件：{}", step.target_files.join(", ")));
    }
    if !step.validation_commands.is_empty() {
        parts.push(format!("验证命令：{}", step.validation_commands.join("; ")));
    }
    if !step.context.is_empty() {
        parts.push(format!("背景：{}", step.context));
    }

    parts.join("\n")
}

/// Build the `constraints` list from the execution policy plus a dual-plan
/// provenance note.
fn build_constraints(policy: &ExecutionPolicy) -> Vec<String> {
    let mut out = Vec::new();
    out.push("本计划由 dual-plan 双模型验证生成，plan 模式不得重新规划覆盖。".to_string());
    if policy.stop_on_error {
        out.push("出错即停止 (stop_on_error = true)。".to_string());
    }
    if policy.require_confirmation_for_high_risk {
        out.push("高风险步骤必须逐确认后再执行。".to_string());
    }
    if policy.auto_execute {
        // The first version forces auto_execute off; surface it as a constraint
        // so the user sees the override.
        out.push("注意：auto_execute 已被强制关闭，必须用户确认后执行。".to_string());
    }
    out
}

/// Collect per-step risks into a single `risks_and_unknowns` string.
fn collect_risks(plan: &FinalExecutionPlan) -> String {
    let mut lines: Vec<String> = Vec::new();
    for step in &plan.todolist {
        let label = match step.risk {
            RiskLevel::High => "高",
            RiskLevel::Medium => "中",
            RiskLevel::Low => "低",
        };
        if step.risk == RiskLevel::High {
            lines.push(format!("[{}] 风险{} — 需确认后执行", step.id, label));
        }
    }
    if lines.is_empty() {
        "无高风险步骤。".to_string()
    } else {
        lines.join("\n")
    }
}

/// Trim + de-duplicate a list of strings (used for critical_files).
fn dedup_strings(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dual_plan::schemas::{ExecutionPolicy, FinalExecutionPlan, RiskLevel, TodoStep};
    use crate::tools::plan::PlanState;

    fn sample_plan() -> FinalExecutionPlan {
        FinalExecutionPlan {
            goal: "迁移配置系统".to_string(),
            summary: "删除旧配置并迁移到 dual_plan".to_string(),
            todolist: vec![
                TodoStep {
                    id: "T1".to_string(),
                    title: "删除旧配置文件".to_string(),
                    objective: "清理废弃配置".to_string(),
                    context: String::new(),
                    target_files: vec!["old_config.toml".to_string()],
                    allowed_actions: Vec::new(),
                    acceptance: "旧文件已删除".to_string(),
                    validation_commands: vec!["ls old_config.toml".to_string()],
                    risk: RiskLevel::High,
                    requires_confirmation: true,
                    status: "pending".to_string(),
                },
                TodoStep {
                    id: "T2".to_string(),
                    title: "新增 dual_plan 配置".to_string(),
                    objective: "写入新配置".to_string(),
                    context: String::new(),
                    target_files: vec!["config.rs".to_string()],
                    allowed_actions: Vec::new(),
                    acceptance: "配置可加载".to_string(),
                    validation_commands: Vec::new(),
                    risk: RiskLevel::Low,
                    requires_confirmation: false,
                    status: "pending".to_string(),
                },
            ],
            execution_policy: ExecutionPolicy::default(),
        }
    }

    #[test]
    fn maps_goal_and_summary() {
        let args = to_update_plan_args(&sample_plan());
        assert_eq!(args.title.as_deref(), Some("迁移配置系统"));
        assert_eq!(
            args.objective.as_deref(),
            Some("删除旧配置并迁移到 dual_plan")
        );
    }

    #[test]
    fn flattens_todolist_to_plan_items() {
        let args = to_update_plan_args(&sample_plan());
        assert_eq!(args.plan.len(), 2);
        assert_eq!(args.plan[0].status, StepStatus::Pending);
        // Flattened step text preserves id, title, objective, acceptance.
        assert!(args.plan[0].step.contains("[T1] 删除旧配置文件"));
        assert!(args.plan[0].step.contains("目标：清理废弃配置"));
        assert!(args.plan[0].step.contains("验收：旧文件已删除"));
        assert!(args.plan[0].step.contains("风险：高"));
        assert!(args.plan[0].step.contains("[需确认]"));
        assert!(args.plan[0].step.contains("目标文件：old_config.toml"));
    }

    #[test]
    fn merges_target_files_into_critical_files() {
        let args = to_update_plan_args(&sample_plan());
        assert!(args.critical_files.contains(&"old_config.toml".to_string()));
        assert!(args.critical_files.contains(&"config.rs".to_string()));
    }

    #[test]
    fn merges_validation_commands_into_verification_plan() {
        let args = to_update_plan_args(&sample_plan());
        assert!(
            args.verification_plan
                .as_deref()
                .unwrap()
                .contains("ls old_config.toml")
        );
    }

    #[test]
    fn constraints_include_dual_plan_provenance() {
        let args = to_update_plan_args(&sample_plan());
        let joined = args.constraints.join("\n");
        assert!(joined.contains("dual-plan"));
        assert!(joined.contains("不得重新规划覆盖"));
        assert!(joined.contains("出错即停止"));
        assert!(joined.contains("高风险步骤必须逐确认"));
    }

    #[test]
    fn high_risk_without_confirmation_is_corrected() {
        let mut plan = sample_plan();
        // T1 is high risk but mark it as not requiring confirmation.
        plan.todolist[0].requires_confirmation = false;
        let args = to_update_plan_args(&plan);
        // The injected step text must now carry [需确认].
        assert!(
            args.plan[0].step.contains("[需确认]"),
            "high-risk step must be corrected to require confirmation"
        );
    }

    #[test]
    fn low_risk_step_keeps_no_confirm_marker() {
        let args = to_update_plan_args(&sample_plan());
        assert!(!args.plan[1].step.contains("[需确认]"));
    }

    #[test]
    fn collect_risks_lists_high_risk_only() {
        let plan = sample_plan();
        let risks = collect_risks(&plan);
        assert!(risks.contains("[T1]"));
        assert!(!risks.contains("[T2]"));
    }

    #[test]
    fn empty_plan_produces_empty_items() {
        let plan = FinalExecutionPlan {
            goal: "g".to_string(),
            summary: "s".to_string(),
            todolist: Vec::new(),
            execution_policy: ExecutionPolicy::default(),
        };
        let args = to_update_plan_args(&plan);
        assert!(args.plan.is_empty());
        assert_eq!(args.title.as_deref(), Some("g"));
    }

    /// Acceptance case 5 (inject part): the `UpdatePlanArgs` produced by the
    /// adapter must be accepted by `PlanState::update` and yield a non-empty
    /// plan with the dual-plan title. This is the closest unit-level check that
    /// the engine's `Op::InjectDualPlan` handler will succeed.
    #[test]
    fn to_update_plan_args_output_is_accepted_by_plan_state() {
        let plan = sample_plan();
        let args = to_update_plan_args(&plan);

        let mut state = PlanState::default();
        state.update(args);

        // The injected plan has the two sample steps, both pending.
        assert!(!state.is_empty());
        assert_eq!(state.steps().len(), 2);
        let snapshot = state.snapshot();
        assert_eq!(snapshot.title.as_deref(), Some("迁移配置系统"));
        assert_eq!(snapshot.items.len(), 2);
        // High-risk step text carries the confirmation marker.
        assert!(snapshot.items[0].step.contains("[需确认]"));
        // All injected steps start pending.
        for item in &snapshot.items {
            assert_eq!(item.status, StepStatus::Pending);
        }
    }
}
