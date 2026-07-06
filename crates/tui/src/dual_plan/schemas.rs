//! Dual-Plan Auto MVP — structured schemas for the A/B/Judge/Finalizer pipeline.
//!
//! Every model output (router, primary, secondary, judge, finalizer) is parsed
//! into one of these serde types. If any step fails to deserialize, the pipeline
//! stops and never enters CodeWhale's plan executor.
//!
//! dual-plan is a plan *enhancer*, not an executor. These types carry only
//! planning text — none of them encode tool calls, file writes, or shell
//! commands.

use serde::{Deserialize, Serialize};

// === Router ===

/// Route chosen by the router for a user input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Normal,
    DualPlan,
}

/// Coarse task classification used by the router.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    Qa,
    Execution,
}

/// Risk level assessed by the router and the finalizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

/// Router output: decides whether a user input takes the normal path or the
/// dual-plan path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteDecision {
    pub route: Route,
    pub task_type: TaskType,
    pub risk_level: RiskLevel,
    pub reason: String,
}

// === Candidate answers (primary / secondary) ===

/// Which model produced a candidate answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Primary,
    Secondary,
}

/// A single model's structured answer to the user task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateAnswer {
    pub model_role: ModelRole,
    pub model_name: String,
    pub answer: String,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub proposed_steps: Vec<String>,
    #[serde(default)]
    pub risks: Vec<String>,
    #[serde(default)]
    pub validation: Vec<String>,
    #[serde(default)]
    pub confidence: Option<f32>,
}

// === Judge ===

/// A disagreement between the primary and secondary answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub topic: String,
    pub primary_view: String,
    pub secondary_view: String,
    pub decision: String,
    pub reason: String,
}

/// Which candidate a unique point came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UniqueSource {
    Primary,
    Secondary,
}

/// A point raised by only one of the two candidates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UniquePoint {
    pub source: UniqueSource,
    pub point: String,
    pub usefulness: String,
}

/// Judge output: consensus, conflicts, unique points, gaps, risks, direction.
///
/// All collection fields default to empty so a judge that omits a section does
/// not abort the pipeline; the `final_direction` is likewise defaulted so a
/// missing narrative does not block the finalizer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgeResult {
    #[serde(default)]
    pub consensus: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<Conflict>,
    #[serde(default)]
    pub unique_points: Vec<UniquePoint>,
    #[serde(default)]
    pub missing_points: Vec<String>,
    #[serde(default)]
    pub risks: Vec<String>,
    #[serde(default)]
    pub final_direction: String,
}

// === Final execution plan ===

/// One step in the finalized execution plan.
///
/// In the first version this is flattened into a single `step` string when
/// injected into CodeWhale's `PlanState` (see `plan_adapter`), because
/// `PlanItemArg` only carries `step` + `status`. The objective, target files,
/// acceptance, risk, and confirmation requirement are preserved inside that
/// step text so the plan executor and the user can still see them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoStep {
    pub id: String,
    pub title: String,
    pub objective: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub target_files: Vec<String>,
    #[serde(default)]
    pub allowed_actions: Vec<String>,
    pub acceptance: String,
    #[serde(default)]
    pub validation_commands: Vec<String>,
    pub risk: RiskLevel,
    #[serde(default)]
    pub requires_confirmation: bool,
    #[serde(default = "default_pending_status")]
    pub status: String,
}

/// Default `TodoStep::status` value: `"pending"`.
fn default_pending_status() -> String {
    "pending".to_string()
}

/// Execution policy attached to the finalized plan.
///
/// Defaults are safety-biased: `auto_execute = false`,
/// `stop_on_error = true`, `require_confirmation_for_high_risk = true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionPolicy {
    #[serde(default)]
    pub auto_execute: bool,
    #[serde(default = "default_true")]
    pub stop_on_error: bool,
    #[serde(default = "default_true")]
    pub require_confirmation_for_high_risk: bool,
}

/// Default `true` for serde `default = "..."` attributes.
fn default_true() -> bool {
    true
}

impl Default for ExecutionPolicy {
    fn default() -> Self {
        Self {
            auto_execute: false,
            stop_on_error: true,
            require_confirmation_for_high_risk: true,
        }
    }
}

/// Finalizer output: the execution plan ready to be adapted into `PlanState`.
///
/// `goal` and `summary` are required; `todolist` and `execution_policy` default
/// so a finalizer that omits the policy still yields a safe policy. The pipeline
/// separately validates that `todolist` is non-empty before proceeding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalExecutionPlan {
    pub goal: String,
    pub summary: String,
    #[serde(default)]
    pub todolist: Vec<TodoStep>,
    #[serde(default)]
    pub execution_policy: ExecutionPolicy,
}

impl FinalExecutionPlan {
    /// Whether every high-risk step is marked as requiring confirmation.
    ///
    /// The pipeline uses this as a safety self-check after parsing: a high-risk
    /// step without `requires_confirmation` is a schema-level red flag.
    #[must_use]
    pub fn high_risk_steps_unconfirmed(&self) -> Vec<&TodoStep> {
        self.todolist
            .iter()
            .filter(|s| s.risk == RiskLevel::High && !s.requires_confirmation)
            .collect()
    }
}

/// The complete result of a dual-plan pipeline run.
///
/// Carries every intermediate output so the UI can present a rich Judge
/// analysis panel before showing the final plan. `final_plan` is the only
/// field consumed by `DualPlanConfirm` / `plan_adapter`.
#[derive(Debug, Clone)]
pub struct PipelineResult {
    /// Primary candidate answer.
    pub primary: CandidateAnswer,
    /// Secondary candidate answer (may be a placeholder on fallback).
    pub secondary: CandidateAnswer,
    /// Judge verdict (consensus, conflicts, unique points, etc.).
    pub judge: JudgeResult,
    /// Finalized execution plan (ready for PlanState injection).
    pub final_plan: FinalExecutionPlan,
    /// Warnings collected during pipeline execution (e.g. "secondary
    /// failed, fell back to primary_only").
    #[cfg_attr(test, allow(dead_code))]
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- RouteDecision ---

    #[test]
    fn parses_dual_plan_route_decision() {
        let json = r#"{
            "route": "dual_plan",
            "task_type": "execution",
            "risk_level": "high",
            "reason": "改造代码，多步骤，高风险"
        }"#;
        let decision: RouteDecision = serde_json::from_str(json).unwrap();
        assert_eq!(decision.route, Route::DualPlan);
        assert_eq!(decision.task_type, TaskType::Execution);
        assert_eq!(decision.risk_level, RiskLevel::High);
        assert_eq!(decision.reason, "改造代码，多步骤，高风险");
    }

    #[test]
    fn parses_normal_route_decision() {
        let json = r#"{
            "route": "normal",
            "task_type": "qa",
            "risk_level": "low",
            "reason": "简单问答"
        }"#;
        let decision: RouteDecision = serde_json::from_str(json).unwrap();
        assert_eq!(decision.route, Route::Normal);
        assert_eq!(decision.task_type, TaskType::Qa);
        assert_eq!(decision.risk_level, RiskLevel::Low);
    }

    #[test]
    fn rejects_unknown_route_variant() {
        let json = r#"{"route": "bogus", "task_type": "qa", "risk_level": "low", "reason": "x"}"#;
        let result: Result<RouteDecision, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    // --- CandidateAnswer ---

    #[test]
    fn parses_candidate_answer_with_defaults() {
        let json = r#"{
            "model_role": "primary",
            "model_name": "deepseek-v4-pro",
            "answer": "方案 A"
        }"#;
        let answer: CandidateAnswer = serde_json::from_str(json).unwrap();
        assert_eq!(answer.model_role, ModelRole::Primary);
        assert_eq!(answer.model_name, "deepseek-v4-pro");
        assert_eq!(answer.answer, "方案 A");
        assert!(answer.assumptions.is_empty());
        assert!(answer.proposed_steps.is_empty());
        assert!(answer.risks.is_empty());
        assert!(answer.validation.is_empty());
        assert_eq!(answer.confidence, None);
    }

    #[test]
    fn parses_candidate_answer_full() {
        let json = r#"{
            "model_role": "secondary",
            "model_name": "glm-5.2",
            "answer": "方案 B",
            "assumptions": ["假设1"],
            "proposed_steps": ["步骤1", "步骤2"],
            "risks": ["风险1"],
            "validation": ["验证1"],
            "confidence": 0.8
        }"#;
        let answer: CandidateAnswer = serde_json::from_str(json).unwrap();
        assert_eq!(answer.model_role, ModelRole::Secondary);
        assert_eq!(answer.proposed_steps, vec!["步骤1", "步骤2"]);
        assert_eq!(answer.risks, vec!["风险1"]);
        assert_eq!(answer.confidence, Some(0.8));
    }

    // --- JudgeResult ---

    #[test]
    fn parses_empty_judge_result() {
        let json = r#"{}"#;
        let judge: JudgeResult = serde_json::from_str(json).unwrap();
        assert!(judge.consensus.is_empty());
        assert!(judge.conflicts.is_empty());
        assert!(judge.unique_points.is_empty());
        assert!(judge.missing_points.is_empty());
        assert!(judge.risks.is_empty());
        assert_eq!(judge.final_direction, "");
    }

    #[test]
    fn parses_judge_result_with_conflict() {
        let json = r#"{
            "consensus": ["都同意先读代码"],
            "conflicts": [
                {
                    "topic": "是否新增模块",
                    "primary_view": "新增",
                    "secondary_view": "复用",
                    "decision": "新增",
                    "reason": "更清晰"
                }
            ],
            "final_direction": "新增 dual_plan 模块"
        }"#;
        let judge: JudgeResult = serde_json::from_str(json).unwrap();
        assert_eq!(judge.consensus, vec!["都同意先读代码"]);
        assert_eq!(judge.conflicts.len(), 1);
        assert_eq!(judge.conflicts[0].topic, "是否新增模块");
        assert_eq!(judge.conflicts[0].decision, "新增");
        assert_eq!(judge.final_direction, "新增 dual_plan 模块");
    }

    // --- FinalExecutionPlan ---

    #[test]
    fn parses_final_plan_with_high_risk_step() {
        let json = r#"{
            "goal": "迁移配置系统",
            "summary": "删除旧配置并迁移到 dual_plan",
            "todolist": [
                {
                    "id": "T1",
                    "title": "删除旧配置文件",
                    "objective": "清理废弃配置",
                    "acceptance": "旧文件已删除",
                    "risk": "high",
                    "requires_confirmation": true
                },
                {
                    "id": "T2",
                    "title": "新增 dual_plan 配置",
                    "objective": "写入新配置",
                    "acceptance": "配置可加载",
                    "risk": "low"
                }
            ],
            "execution_policy": {
                "auto_execute": false,
                "stop_on_error": true,
                "require_confirmation_for_high_risk": true
            }
        }"#;
        let plan: FinalExecutionPlan = serde_json::from_str(json).unwrap();
        assert_eq!(plan.goal, "迁移配置系统");
        assert_eq!(plan.todolist.len(), 2);
        assert_eq!(plan.todolist[0].risk, RiskLevel::High);
        assert!(plan.todolist[0].requires_confirmation);
        assert_eq!(plan.todolist[1].risk, RiskLevel::Low);
        assert!(!plan.todolist[1].requires_confirmation);
        assert_eq!(plan.todolist[1].status, "pending");
        assert!(!plan.execution_policy.auto_execute);
    }

    #[test]
    fn final_plan_defaults_policy_when_missing() {
        let json = r#"{
            "goal": "g",
            "summary": "s",
            "todolist": []
        }"#;
        let plan: FinalExecutionPlan = serde_json::from_str(json).unwrap();
        assert!(!plan.execution_policy.auto_execute);
        assert!(plan.execution_policy.stop_on_error);
        assert!(plan.execution_policy.require_confirmation_for_high_risk);
    }

    #[test]
    fn detects_high_risk_step_without_confirmation() {
        let json = r#"{
            "goal": "g",
            "summary": "s",
            "todolist": [
                {"id": "T1", "title": "t", "objective": "o", "acceptance": "a", "risk": "high", "requires_confirmation": false}
            ]
        }"#;
        let plan: FinalExecutionPlan = serde_json::from_str(json).unwrap();
        let unconfirmed = plan.high_risk_steps_unconfirmed();
        assert_eq!(unconfirmed.len(), 1);
        assert_eq!(unconfirmed[0].id, "T1");
    }

    #[test]
    fn rejects_invalid_json() {
        let json = r#"{"route": "dual_plan", broken}"#;
        let result: Result<RouteDecision, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    // --- round-trip ---

    #[test]
    fn route_decision_round_trips() {
        let original = RouteDecision {
            route: Route::DualPlan,
            task_type: TaskType::Execution,
            risk_level: RiskLevel::Medium,
            reason: "test".to_string(),
        };
        let serialized = serde_json::to_string(&original).unwrap();
        let parsed: RouteDecision = serde_json::from_str(&serialized).unwrap();
        assert_eq!(original, parsed);
    }

    #[test]
    fn final_plan_round_trips() {
        let original = FinalExecutionPlan {
            goal: "g".to_string(),
            summary: "s".to_string(),
            todolist: vec![TodoStep {
                id: "T1".to_string(),
                title: "t".to_string(),
                objective: "o".to_string(),
                context: String::new(),
                target_files: vec!["a.rs".to_string()],
                allowed_actions: Vec::new(),
                acceptance: "a".to_string(),
                validation_commands: vec!["cargo test".to_string()],
                risk: RiskLevel::Medium,
                requires_confirmation: false,
                status: "pending".to_string(),
            }],
            execution_policy: ExecutionPolicy::default(),
        };
        let serialized = serde_json::to_string(&original).unwrap();
        let parsed: FinalExecutionPlan = serde_json::from_str(&serialized).unwrap();
        assert_eq!(original, parsed);
    }
}
