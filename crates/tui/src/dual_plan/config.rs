//! Dual-Plan Auto MVP — configuration.
//!
//! `[dual_plan]` table in `config.toml`. All fields have safe defaults so the
//! table can be partial or absent: `enabled = true`, `mode = "auto"`,
//! `auto_execute = false`, `require_confirm_before_execute = true`.

use serde::Deserialize;

/// When to invoke the dual-plan pipeline for a plain user input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DualPlanMode {
    /// Plain inputs are first classified by rules (and the router model when
    /// rules are inconclusive).
    Auto,
    /// Plain inputs always enter the dual-plan pipeline.
    Always,
    /// Plain inputs never enter the dual-plan pipeline (`/dual-plan` still
    /// forces it when `enabled = true`).
    Never,
}

impl Default for DualPlanMode {
    fn default() -> Self {
        Self::Auto
    }
}

fn default_enabled() -> bool {
    true
}

fn default_timeout_seconds() -> u64 {
    60
}

fn default_temperature() -> f32 {
    0.2
}

fn default_router_temperature() -> f32 {
    0.0
}

fn default_false() -> bool {
    false
}

fn default_true() -> bool {
    true
}

/// Dual-plan pipeline configuration (`[dual_plan]` table in `config.toml`).
///
/// Model fields are `Option<String>`: when unset, the pipeline falls back to
/// the active session model. `auto_execute` is forced `false` in the first
/// version; `require_confirm_before_execute` is forced `true`.
#[derive(Debug, Clone, Deserialize)]
pub struct DualPlanConfig {
    /// Master switch. When `false`, the router returns `normal` for every plain
    /// input. `/dual-plan` is also refused when this is `false`.
    #[serde(default = "default_enabled")]
    pub enabled: bool,

    /// Routing mode: `auto` | `always` | `never`.
    #[serde(default)]
    pub mode: DualPlanMode,

    /// Model used for the primary candidate answer.
    #[serde(default)]
    pub primary_model: Option<String>,
    /// Model used for the secondary candidate answer.
    #[serde(default)]
    pub secondary_model: Option<String>,
    /// Model used for the judge stage.
    #[serde(default)]
    pub judge_model: Option<String>,
    /// Model used for the finalizer stage.
    #[serde(default)]
    pub finalizer_model: Option<String>,
    /// Model used for the router fallback when rules are inconclusive.
    #[serde(default)]
    pub router_model: Option<String>,

    /// Per-LLM-call timeout in seconds.
    #[serde(default = "default_timeout_seconds")]
    pub timeout_seconds: u64,
    /// Sampling temperature for primary/secondary/judge/finalizer.
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    /// Sampling temperature for the router model fallback.
    #[serde(default = "default_router_temperature")]
    pub router_temperature: f32,

    /// First version: always `false`. The plan is never executed without user
    /// confirmation.
    #[serde(default = "default_false")]
    pub auto_execute: bool,
    /// First version: always `true`. The user must confirm before the plan
    /// enters the plan executor.
    #[serde(default = "default_true")]
    pub require_confirm_before_execute: bool,
    /// When `true` (default), `mode = "auto"` tries keyword rules before
    /// calling the router model.
    #[serde(default = "default_true")]
    pub rule_first: bool,

    // ── Phase 4: stage‑level timeout / retry / fallback ──
    /// Fallback strategy when a stage fails.
    #[serde(default)]
    pub fallback_strategy: DualPlanFallbackStrategy,

    /// Per‑stage timeout overrides (seconds).  When unset, fall back to
    /// `timeout_seconds`.
    #[serde(default)]
    pub primary_timeout_seconds: Option<u64>,
    #[serde(default)]
    pub secondary_timeout_seconds: Option<u64>,
    #[serde(default)]
    pub judge_timeout_seconds: Option<u64>,
    #[serde(default)]
    pub finalizer_timeout_seconds: Option<u64>,

    /// Per‑stage retry counts on transient errors.  Default 0 (no retry).
    #[serde(default)]
    pub primary_retries: u32,
    #[serde(default)]
    pub secondary_retries: u32,
    #[serde(default)]
    pub judge_retries: u32,
    #[serde(default)]
    pub finalizer_retries: u32,
}

/// Fallback behaviour when a pipeline stage fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DualPlanFallbackStrategy {
    /// Any failure → abort the pipeline.
    Abort,
    /// Primary failure → abort.  Secondary / judge failure → fall back to
    /// primary‑only plan.
    PrimaryOnly,
}

impl Default for DualPlanFallbackStrategy {
    fn default() -> Self {
        Self::Abort
    }
}

impl Default for DualPlanConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            mode: DualPlanMode::default(),
            primary_model: None,
            secondary_model: None,
            judge_model: None,
            finalizer_model: None,
            router_model: None,
            timeout_seconds: default_timeout_seconds(),
            temperature: default_temperature(),
            router_temperature: default_router_temperature(),
            auto_execute: default_false(),
            require_confirm_before_execute: default_true(),
            rule_first: default_true(),
            fallback_strategy: DualPlanFallbackStrategy::default(),
            primary_timeout_seconds: None,
            secondary_timeout_seconds: None,
            judge_timeout_seconds: None,
            finalizer_timeout_seconds: None,
            primary_retries: 0,
            secondary_retries: 0,
            judge_retries: 0,
            finalizer_retries: 0,
        }
    }
}

impl DualPlanConfig {
    /// Resolve the model name for a given stage, falling back to the session
    /// model when the stage model is unset.
    #[must_use]
    pub fn resolve_model<'a>(&'a self, stage: DualPlanStage, session_model: &'a str) -> &'a str {
        match stage {
            DualPlanStage::Primary => self.primary_model.as_deref(),
            DualPlanStage::Secondary => self.secondary_model.as_deref(),
            DualPlanStage::Judge => self.judge_model.as_deref(),
            DualPlanStage::Finalizer => self.finalizer_model.as_deref(),
            DualPlanStage::Router => self.router_model.as_deref(),
        }
        .unwrap_or(session_model)
    }

    /// Resolve timeout in seconds for a stage, falling back to global.
    #[must_use]
    pub fn resolve_timeout_seconds(&self, stage: DualPlanStage) -> u64 {
        match stage {
            DualPlanStage::Primary => self.primary_timeout_seconds.unwrap_or(self.timeout_seconds),
            DualPlanStage::Secondary => self
                .secondary_timeout_seconds
                .unwrap_or(self.timeout_seconds),
            DualPlanStage::Judge => self.judge_timeout_seconds.unwrap_or(self.timeout_seconds),
            DualPlanStage::Finalizer => self
                .finalizer_timeout_seconds
                .unwrap_or(self.timeout_seconds),
            DualPlanStage::Router => self.timeout_seconds,
        }
    }

    /// Resolve retry count for a stage.
    #[must_use]
    pub fn resolve_retries(&self, stage: DualPlanStage) -> u32 {
        match stage {
            DualPlanStage::Primary => self.primary_retries,
            DualPlanStage::Secondary => self.secondary_retries,
            DualPlanStage::Judge => self.judge_retries,
            DualPlanStage::Finalizer => self.finalizer_retries,
            DualPlanStage::Router => 0,
        }
    }
}

/// Which pipeline stage a model resolution is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DualPlanStage {
    Primary,
    Secondary,
    Judge,
    Finalizer,
    Router,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe() {
        let c = DualPlanConfig::default();
        assert!(c.enabled);
        assert_eq!(c.mode, DualPlanMode::Auto);
        assert_eq!(c.timeout_seconds, 60);
        assert!((c.temperature - 0.2).abs() < f32::EPSILON);
        assert!((c.router_temperature - 0.0).abs() < f32::EPSILON);
        assert!(!c.auto_execute);
        assert!(c.require_confirm_before_execute);
        assert!(c.rule_first);
        assert!(c.primary_model.is_none());
    }

    #[test]
    fn parses_full_config() {
        let toml = r#"
enabled = true
mode = "always"
primary_model = "model-a"
secondary_model = "model-b"
judge_model = "model-c"
finalizer_model = "model-c"
router_model = "model-c"
timeout_seconds = 90
temperature = 0.3
router_temperature = 0.1
auto_execute = false
require_confirm_before_execute = true
rule_first = true
"#;
        let c: DualPlanConfig = toml::from_str(toml).unwrap();
        assert!(c.enabled);
        assert_eq!(c.mode, DualPlanMode::Always);
        assert_eq!(c.primary_model.as_deref(), Some("model-a"));
        assert_eq!(c.judge_model.as_deref(), Some("model-c"));
        assert_eq!(c.timeout_seconds, 90);
        assert!((c.temperature - 0.3).abs() < f32::EPSILON);
    }

    #[test]
    fn parses_partial_config_uses_defaults() {
        let toml = r#"mode = "never""#;
        let c: DualPlanConfig = toml::from_str(toml).unwrap();
        assert!(c.enabled);
        assert_eq!(c.mode, DualPlanMode::Never);
        assert!(!c.auto_execute);
        assert!(c.require_confirm_before_execute);
    }

    #[test]
    fn resolve_model_falls_back_to_session_model() {
        let c = DualPlanConfig::default();
        assert_eq!(
            c.resolve_model(DualPlanStage::Primary, "deepseek-v4-pro"),
            "deepseek-v4-pro"
        );
    }

    #[test]
    fn resolve_model_uses_stage_model_when_set() {
        let toml = r#"primary_model = "glm-5.2""#;
        let c: DualPlanConfig = toml::from_str(toml).unwrap();
        assert_eq!(
            c.resolve_model(DualPlanStage::Primary, "deepseek-v4-pro"),
            "glm-5.2"
        );
        // unset stages still fall back
        assert_eq!(
            c.resolve_model(DualPlanStage::Judge, "deepseek-v4-pro"),
            "deepseek-v4-pro"
        );
    }
}
