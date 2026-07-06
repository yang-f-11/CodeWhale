//! Dual-Plan Auto MVP — router.
//!
//! The router decides whether a plain user input should take the normal
//! CodeWhale path or enter the dual-plan pipeline. It is a *router only*: it
//! never calls tools, writes files, or runs commands. The only side effect it
//! can have is producing a [`RouteDecision`].
//!
//! Stage 4 implements the rule-based classifier and the `mode` switch
//! (`auto` | `always` | `never`). The `router_model` LLM fallback is a reserved
//! seam: when rules are inconclusive in `auto` mode, the router returns a
//! conservative `normal` decision and marks the reason so stage 5 can replace
//! it with a real model call.

use super::config::{DualPlanConfig, DualPlanMode};
use super::schemas::{RiskLevel, Route, RouteDecision, TaskType};

/// Keyword groups, ordered by priority: high-risk > dual-plan > normal.
///
/// Matching is case-insensitive substring (`contains`); English keywords are
/// matched against the lowercased input, Chinese keywords are unchanged.
const HIGH_RISK_KEYWORDS: &[&str] = &[
    "删除",
    "覆盖",
    "迁移数据库",
    "reset",
    "rm -rf",
    "生产环境",
    "密钥",
    "token",
    "权限",
    "清空",
    "重置",
];

const DUAL_PLAN_KEYWORDS: &[&str] = &[
    "改造",
    "实现",
    "重构",
    "修复",
    "部署",
    "接入",
    "集成",
    "开发",
    "搭建",
    "修改代码",
    "改代码",
    "执行",
    "架构",
    "技术方案",
    "agent 框架",
    "plan 模式",
    "goal 模式",
    "迁移",
    "配置变更",
    "测试计划",
    "风险评估",
    "持久化风险",
    "配置损坏",
    "重启读取",
    "回滚",
    "测试覆盖",
];

const NORMAL_KEYWORDS: &[&str] = &[
    "是什么",
    "什么意思",
    "解释一下",
    "区别是什么",
    "为什么",
    "翻译",
    "润色",
];

/// The dual-plan router. Owns a [`DualPlanConfig`] snapshot and classifies user
/// input into a [`RouteDecision`].
#[derive(Debug, Clone)]
pub struct Router {
    config: DualPlanConfig,
}

impl Router {
    /// Build a router from a dual-plan configuration.
    #[must_use]
    pub fn new(config: DualPlanConfig) -> Self {
        Self { config }
    }

    /// Build a router from the default configuration.
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::new(DualPlanConfig::default())
    }

    /// The configuration this router was built with.
    #[must_use]
    pub fn config(&self) -> &DualPlanConfig {
        &self.config
    }

    /// Classify a plain user input.
    ///
    /// Decision order:
    /// 1. `enabled = false` → `normal`.
    /// 2. `mode = never` → `normal`.
    /// 3. `mode = always` → `dual_plan`.
    /// 4. `mode = auto`:
    ///    - `rule_first = true` → try [`Self::route_by_rules`]; on a hit return
    ///      it, on a miss fall through to the router-model seam.
    ///    - `rule_first = false` → go straight to the router-model seam.
    /// 5. Router-model seam (stage 4): returns a conservative `normal` decision
    ///    whose `reason` notes the fallback is not wired yet. Stage 5 replaces
    ///    this with a real LLM call using `router_model`.
    #[must_use]
    pub fn route(&self, user_input: &str) -> RouteDecision {
        if !self.config.enabled {
            return normal_decision("dual-plan 未启用 (enabled = false)");
        }

        match self.config.mode {
            DualPlanMode::Never => normal_decision("mode = never，禁用 dual-plan"),
            DualPlanMode::Always => dual_plan_decision(
                TaskType::Execution,
                RiskLevel::Medium,
                "mode = always，强制 dual-plan",
            ),
            DualPlanMode::Auto => {
                if self.config.rule_first {
                    if let Some(decision) = self.route_by_rules(user_input) {
                        return decision;
                    }
                }
                // STAGE 5 SEAM: when rules are inconclusive (or rule_first is
                // off), call router_model via the LLM client and parse a
                // RouteDecision. Until then, fall back to the safe normal path
                // so an undecided input never silently enters dual-plan.
                normal_decision("规则未命中，router_model 兜底待阶段 5 接入（当前保守走 normal）")
            }
        }
    }

    /// Pure rule-based classification. Returns `None` when no keyword group
    /// matches, so the caller can fall back to the router model.
    ///
    /// Priority: high-risk > dual-plan > normal. The first matching group wins.
    #[must_use]
    pub fn route_by_rules(&self, user_input: &str) -> Option<RouteDecision> {
        let lower = user_input.to_lowercase();

        if let Some(kw) = first_match(&lower, HIGH_RISK_KEYWORDS) {
            return Some(dual_plan_decision(
                TaskType::Execution,
                RiskLevel::High,
                &format!("命中高风险关键词: {kw}"),
            ));
        }

        if let Some(kw) = first_match(&lower, DUAL_PLAN_KEYWORDS) {
            return Some(dual_plan_decision(
                TaskType::Execution,
                RiskLevel::Medium,
                &format!("命中 dual-plan 关键词: {kw}"),
            ));
        }

        if let Some(kw) = first_match(&lower, NORMAL_KEYWORDS) {
            return Some(normal_decision(&format!("命中普通问答关键词: {kw}")));
        }

        None
    }
}

/// Find the first keyword in `keywords` that is a case-insensitive substring of
/// `haystack` (already lowercased by the caller).
fn first_match<'a>(haystack: &str, keywords: &[&'a str]) -> Option<&'a str> {
    keywords.iter().copied().find(|kw| haystack.contains(kw))
}

/// Build a `normal` route decision.
fn normal_decision(reason: &str) -> RouteDecision {
    RouteDecision {
        route: Route::Normal,
        task_type: TaskType::Qa,
        risk_level: RiskLevel::Low,
        reason: reason.to_string(),
    }
}

/// Build a `dual_plan` route decision with a given task type and risk level.
fn dual_plan_decision(task_type: TaskType, risk_level: RiskLevel, reason: &str) -> RouteDecision {
    RouteDecision {
        route: Route::DualPlan,
        task_type,
        risk_level,
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dual_plan::config::DualPlanConfig;

    // --- Acceptance cases (required by stage 4) ---

    #[test]
    fn simple_qa_is_normal_low() {
        let router = Router::with_defaults();
        let d = router.route("什么是 FastAPI？");
        assert_eq!(d.route, Route::Normal);
        assert_eq!(d.task_type, TaskType::Qa);
        assert_eq!(d.risk_level, RiskLevel::Low);
    }

    #[test]
    fn refactor_task_is_dual_plan_medium() {
        let router = Router::with_defaults();
        let d = router.route("改造 CodeWhale，加入双模型验证模式");
        assert_eq!(d.route, Route::DualPlan);
        assert_eq!(d.task_type, TaskType::Execution);
        assert_eq!(d.risk_level, RiskLevel::Medium);
    }

    #[test]
    fn delete_and_migrate_is_dual_plan_high() {
        let router = Router::with_defaults();
        let d = router.route("删除旧配置文件并迁移到新的 dual_plan 配置系统");
        assert_eq!(d.route, Route::DualPlan);
        assert_eq!(d.task_type, TaskType::Execution);
        assert_eq!(d.risk_level, RiskLevel::High);
    }

    #[test]
    fn explain_basemodel_is_normal_low() {
        let router = Router::with_defaults();
        let d = router.route("解释一下 BaseModel 是什么意思");
        assert_eq!(d.route, Route::Normal);
        assert_eq!(d.task_type, TaskType::Qa);
        assert_eq!(d.risk_level, RiskLevel::Low);
    }

    #[test]
    fn fix_startup_failure_is_dual_plan_medium() {
        let router = Router::with_defaults();
        let d = router.route("帮我修复项目启动失败的问题");
        assert_eq!(d.route, Route::DualPlan);
        assert_eq!(d.task_type, TaskType::Execution);
        assert_eq!(d.risk_level, RiskLevel::Medium);
    }

    // --- Mode switch ---

    #[test]
    fn mode_never_forces_normal_even_for_execution_keyword() {
        let mut cfg = DualPlanConfig::default();
        cfg.mode = DualPlanMode::Never;
        let router = Router::new(cfg);
        let d = router.route("改造项目架构");
        assert_eq!(d.route, Route::Normal);
    }

    #[test]
    fn mode_always_forces_dual_plan_even_for_qa() {
        let mut cfg = DualPlanConfig::default();
        cfg.mode = DualPlanMode::Always;
        let router = Router::new(cfg);
        let d = router.route("什么是 FastAPI？");
        assert_eq!(d.route, Route::DualPlan);
        assert_eq!(d.risk_level, RiskLevel::Medium);
    }

    #[test]
    fn disabled_forces_normal() {
        let mut cfg = DualPlanConfig::default();
        cfg.enabled = false;
        let router = Router::new(cfg);
        let d = router.route("改造项目架构");
        assert_eq!(d.route, Route::Normal);
        assert!(d.reason.contains("未启用"));
    }

    // --- Priority: high-risk beats dual-plan beats normal ---

    #[test]
    fn high_risk_keyword_beats_dual_plan_keyword() {
        // "删除" (high-risk) and "迁移" (dual-plan) both present -> high wins.
        let router = Router::with_defaults();
        let d = router.route_by_rules("删除并迁移配置").unwrap();
        assert_eq!(d.risk_level, RiskLevel::High);
        assert!(d.reason.contains("删除"));
    }

    #[test]
    fn dual_plan_keyword_beats_normal_keyword() {
        // "修复" (dual-plan) present, no high-risk -> dual-plan medium.
        let router = Router::with_defaults();
        let d = router.route_by_rules("修复后解释一下").unwrap();
        assert_eq!(d.route, Route::DualPlan);
        assert_eq!(d.risk_level, RiskLevel::Medium);
    }

    #[test]
    fn english_keywords_match_case_insensitively() {
        let router = Router::with_defaults();
        let d = router
            .route_by_rules("Please reset the production environment")
            .unwrap();
        assert_eq!(d.risk_level, RiskLevel::High);
        let d2 = router.route_by_rules("run RM -RF on /").unwrap();
        assert_eq!(d2.risk_level, RiskLevel::High);
    }

    // --- Router-model seam (stage 4: conservative fallback) ---

    #[test]
    fn unmatched_input_falls_back_to_normal_with_seam_note() {
        let router = Router::with_defaults();
        // No keyword from any group.
        let d = router.route("xyzzy quux frobnicate");
        assert_eq!(d.route, Route::Normal);
        assert!(d.reason.contains("阶段 5"));
    }

    #[test]
    fn rule_first_false_skips_rules_and_uses_seam() {
        let mut cfg = DualPlanConfig::default();
        cfg.rule_first = false;
        let router = Router::new(cfg);
        // Even with a clear execution keyword, rule_first=false goes to seam.
        let d = router.route("改造项目架构");
        assert_eq!(d.route, Route::Normal);
        assert!(d.reason.contains("阶段 5"));
    }

    #[test]
    fn route_by_rules_returns_none_when_no_keyword_matches() {
        let router = Router::with_defaults();
        assert!(router.route_by_rules("xyzzy quux").is_none());
    }

    // --- Phase 3: extended complex-task keywords ---

    #[test]
    fn complex_risk_persistence_phrases_are_dual_plan() {
        let router = Router::with_defaults();
        for input in [
            "请评估持久化风险和配置损坏的可能性",
            "分析重启读取流程中的回滚策略",
            "编写测试计划和测试覆盖方案",
            "风险评估与回滚机制",
        ] {
            let d = router.route(input);
            assert_eq!(
                d.route,
                Route::DualPlan,
                "input={input:?}: expected DualPlan, got {d:?}"
            );
            assert_eq!(d.task_type, TaskType::Execution);
        }
    }

    #[test]
    fn simple_qa_still_normal_with_new_keywords_nearby() {
        let router = Router::with_defaults();
        let d = router.route("Rust 中 Option 和 Result 的区别是什么？");
        assert_eq!(
            d.route,
            Route::Normal,
            "simple QA must not be dual-plan: {d:?}"
        );
        assert_eq!(d.task_type, TaskType::Qa);
    }
}
