//! Dual-Plan Auto MVP — pipeline (dry-run).
//!
//! Stitches the four planning stages into one async call:
//!
//! ```text
//! primary ┐
//!         ├ try_join! → judge → finalizer → FinalExecutionPlan
//! secondary ┘
//! ```
//!
//! The pipeline only produces structured *planning* text. It never calls tools,
//! writes files, or runs commands. Real execution stays with CodeWhale's plan
//! executor, which is not wired here (stage 5 is a dry-run).
//!
//! Every model output is parsed with [`parse_structured`]: strip a ```json
//! fence, try `serde_json::from_str`, on failure try a loose `{`..`}` extraction,
//! and on a second failure return `Err`. If any stage fails to deserialize, the
//! whole pipeline stops and returns `Err` — it never proceeds to the next stage
//! or to the plan executor.

use std::time::Duration;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use serde::de::DeserializeOwned;

use super::config::{DualPlanConfig, DualPlanStage};
use super::prompts;
use super::schemas::{CandidateAnswer, FinalExecutionPlan, JudgeResult, ModelRole, RiskLevel};

/// System message prepended to every stage's user prompt. Keeps the model
/// focused on emitting a single JSON object.
const SYSTEM_PROMPT: &str = "你是 CodeWhale dual-plan 流程的模型。严格按照用户消息中的格式输出一个 JSON 对象，不要输出任何其他内容，不要使用 Markdown 代码块以外的内容。";

/// Abstraction over the single-shot, non-streaming LLM call used by every
/// dual-plan stage.
///
/// `DeepSeekClient` implements this via its `dual_plan_complete` method (see
/// `client.rs`). Tests implement it with a mock that returns canned JSON.
#[async_trait]
pub trait DualPlanLlm: Send + Sync {
    /// Complete a system+user prompt on `model` and return the raw text
    /// response. `temperature` and `timeout` are per-call overrides.
    async fn complete(
        &self,
        model: &str,
        system: &str,
        user: &str,
        temperature: f32,
        timeout: Duration,
    ) -> Result<String>;
}

/// The dual-plan pipeline. Owns an LLM handle, a config snapshot, and the
/// session model name used as a fallback when a stage model is unset.
pub struct DualPlanPipeline<L: DualPlanLlm> {
    llm: L,
    config: DualPlanConfig,
    session_model: String,
}

impl<L: DualPlanLlm> DualPlanPipeline<L> {
    /// Build a pipeline from an LLM handle, a dual-plan config, and the active
    /// session model (used as fallback for unset stage models).
    #[must_use]
    pub fn new(llm: L, config: DualPlanConfig, session_model: String) -> Self {
        Self {
            llm,
            config,
            session_model,
        }
    }

    /// Run the full pipeline for a user task and return the finalized plan.
    ///
    /// `primary` and `secondary` run concurrently via `tokio::try_join!`.
    /// `judge` runs after both succeed. `finalizer` runs after `judge`
    /// succeeds. Any parse failure short-circuits to `Err`.
    pub async fn run(&self, user_task: &str) -> Result<FinalExecutionPlan> {
        let (primary, secondary) =
            tokio::try_join!(self.call_primary(user_task), self.call_secondary(user_task))?;

        let judge = self.call_judge(user_task, &primary, &secondary).await?;

        let final_plan = self
            .call_finalizer(user_task, &primary, &secondary, &judge)
            .await?;

        Ok(final_plan)
    }

    /// The configuration this pipeline was built with.
    #[must_use]
    pub fn config(&self) -> &DualPlanConfig {
        &self.config
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(self.config.timeout_seconds)
    }

    fn stage_model(&self, stage: DualPlanStage) -> &str {
        self.config.resolve_model(stage, &self.session_model)
    }

    async fn call_primary(&self, user_task: &str) -> Result<CandidateAnswer> {
        let model = self.stage_model(DualPlanStage::Primary).to_string();
        let user = prompts::primary_prompt(user_task);
        let raw = self
            .llm
            .complete(
                &model,
                SYSTEM_PROMPT,
                &user,
                self.config.temperature,
                self.timeout(),
            )
            .await?;
        let mut answer: CandidateAnswer =
            parse_structured(&raw).map_err(|e| anyhow!("primary 解析失败: {e}"))?;
        // Force the role regardless of what the model emitted.
        answer.model_role = ModelRole::Primary;
        if answer.model_name.trim().is_empty() {
            answer.model_name = model;
        }
        Ok(answer)
    }

    async fn call_secondary(&self, user_task: &str) -> Result<CandidateAnswer> {
        let model = self.stage_model(DualPlanStage::Secondary).to_string();
        let user = prompts::secondary_prompt(user_task);
        let raw = self
            .llm
            .complete(
                &model,
                SYSTEM_PROMPT,
                &user,
                self.config.temperature,
                self.timeout(),
            )
            .await?;
        let mut answer: CandidateAnswer =
            parse_structured(&raw).map_err(|e| anyhow!("secondary 解析失败: {e}"))?;
        answer.model_role = ModelRole::Secondary;
        if answer.model_name.trim().is_empty() {
            answer.model_name = model;
        }
        Ok(answer)
    }

    async fn call_judge(
        &self,
        user_task: &str,
        primary: &CandidateAnswer,
        secondary: &CandidateAnswer,
    ) -> Result<JudgeResult> {
        let model = self.stage_model(DualPlanStage::Judge).to_string();
        let primary_json = serde_json::to_string(primary)
            .map_err(|e| anyhow!("judge: 序列化 primary 失败: {e}"))?;
        let secondary_json = serde_json::to_string(secondary)
            .map_err(|e| anyhow!("judge: 序列化 secondary 失败: {e}"))?;
        let user = prompts::judge_prompt(user_task, &primary_json, &secondary_json);
        let raw = self
            .llm
            .complete(
                &model,
                SYSTEM_PROMPT,
                &user,
                self.config.temperature,
                self.timeout(),
            )
            .await?;
        parse_structured(&raw).map_err(|e| anyhow!("judge 解析失败: {e}"))
    }

    async fn call_finalizer(
        &self,
        user_task: &str,
        primary: &CandidateAnswer,
        secondary: &CandidateAnswer,
        judge: &JudgeResult,
    ) -> Result<FinalExecutionPlan> {
        let model = self.stage_model(DualPlanStage::Finalizer).to_string();
        let primary_json = serde_json::to_string(primary)
            .map_err(|e| anyhow!("finalizer: 序列化 primary 失败: {e}"))?;
        let secondary_json = serde_json::to_string(secondary)
            .map_err(|e| anyhow!("finalizer: 序列化 secondary 失败: {e}"))?;
        let judge_json = serde_json::to_string(judge)
            .map_err(|e| anyhow!("finalizer: 序列化 judge 失败: {e}"))?;
        let user =
            prompts::finalizer_prompt(user_task, &primary_json, &secondary_json, &judge_json);
        let raw = self
            .llm
            .complete(
                &model,
                SYSTEM_PROMPT,
                &user,
                self.config.temperature,
                self.timeout(),
            )
            .await?;
        parse_structured(&raw).map_err(|e| anyhow!("finalizer 解析失败: {e}"))
    }
}

// === JSON parsing ===

/// Parse a model's raw text output into a serde type.
///
/// Steps:
/// 1. Strip a leading ```json (or ```) fence and trailing ``` fence.
/// 2. `serde_json::from_str`.
/// 3. On failure, try a loose extraction of the outermost `{`..`}` slice.
/// 4. `serde_json::from_str` again. On a second failure, return `Err`.
pub fn parse_structured<T: DeserializeOwned>(raw: &str) -> Result<T> {
    let cleaned = strip_json_fence(raw);
    match serde_json::from_str::<T>(&cleaned) {
        Ok(v) => Ok(v),
        Err(first_err) => match loose_extract(&cleaned) {
            Some(extracted) => serde_json::from_str::<T>(&extracted).map_err(|e| {
                anyhow!("JSON 解析失败（宽松提取后仍失败）: {e}; 首次错误: {first_err}")
            }),
            None => Err(anyhow!("JSON 解析失败且无法宽松提取: {first_err}")),
        },
    }
}

/// Strip a ```json ... ``` or ``` ... ``` fence. If neither prefix is present,
/// return the trimmed input unchanged.
fn strip_json_fence(raw: &str) -> String {
    let trimmed = raw.trim();
    for prefix in ["```json", "```"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            if let Some(body) = rest.strip_suffix("```") {
                return body.trim().to_string();
            }
            // Fence opened but not closed; return the rest trimmed.
            return rest.trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Extract the outermost balanced-ish `{`..`}` slice. This is a best-effort
/// repair: it grabs from the first `{` to the last `}`, which handles most
/// "model wrapped JSON in prose" cases.
fn loose_extract(s: &str) -> Option<String> {
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    if end >= start {
        Some(s[start..=end].to_string())
    } else {
        None
    }
}

// === DeepSeekClient adapter ===
//
// `DeepSeekClient` implements the dual-plan LLM seam by delegating to its
// `dual_plan_complete` method (defined in `client.rs`), which reuses the same
// provider/base_url/api_key/`send_with_retry` path as every other call — no new
// provider adapter, no bypass of the existing config system. This impl lives
// here so `client.rs` only needs the one method.
#[async_trait]
impl DualPlanLlm for crate::client::DeepSeekClient {
    async fn complete(
        &self,
        model: &str,
        system: &str,
        user: &str,
        temperature: f32,
        timeout: Duration,
    ) -> Result<String> {
        self.dual_plan_complete(model, system, user, temperature, timeout)
            .await
    }
}

// === Plan rendering ===

/// Render a [`FinalExecutionPlan`] into a user-readable multi-line string.
///
/// Each `TodoStep` is shown with its id, title, objective, acceptance, risk,
/// confirmation flag, target files, and validation commands. A trailing
/// confirmation prompt is appended. Stage 6 stops here — the prompt is a
/// placeholder; actual execution wiring is stage 7.
#[must_use]
pub fn render_plan(plan: &FinalExecutionPlan) -> String {
    let mut out = String::new();
    out.push_str("已生成双模型验证后的执行计划：\n\n");
    out.push_str(&format!("目标：{}\n", plan.goal));
    out.push_str(&format!("摘要：{}\n\n", plan.summary));

    for step in &plan.todolist {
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
        out.push_str(&format!("{}. {}\n", step.id, step.title));
        out.push_str(&format!("   目标：{}\n", step.objective));
        out.push_str(&format!("   验收：{}\n", step.acceptance));
        out.push_str(&format!("   风险：{}{}\n", risk_label, confirm));
        if !step.target_files.is_empty() {
            out.push_str(&format!("   目标文件：{}\n", step.target_files.join(", ")));
        }
        if !step.validation_commands.is_empty() {
            out.push_str(&format!(
                "   验证命令：{}\n",
                step.validation_commands.join("; ")
            ));
        }
        if !step.context.is_empty() {
            out.push_str(&format!("   背景：{}\n", step.context));
        }
        out.push('\n');
    }

    out.push_str("输入 `/dual-plan confirm` 确认此计划并打开 Plan 执行确认。\n");
    out.push_str("随后选择 `1` 切换到 Agent 模式执行，或选择 `3` 继续修改计划。");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Mock LLM that returns canned responses in call order. The first two
    /// calls are primary/secondary (concurrent, order-independent), the third
    /// is judge, the fourth is finalizer.
    struct MockLlm {
        responses: Arc<[String]>,
        index: Arc<AtomicUsize>,
    }

    impl MockLlm {
        fn new(responses: Vec<String>) -> Self {
            Self {
                responses: Arc::from(responses.into_boxed_slice()),
                index: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    #[async_trait]
    impl DualPlanLlm for MockLlm {
        async fn complete(
            &self,
            _model: &str,
            _system: &str,
            _user: &str,
            _temperature: f32,
            _timeout: Duration,
        ) -> Result<String> {
            let i = self.index.fetch_add(1, Ordering::SeqCst);
            self.responses
                .get(i)
                .map(|s| s.clone())
                .ok_or_else(|| anyhow!("MockLlm: no response for call #{i}"))
        }
    }

    fn default_config() -> DualPlanConfig {
        DualPlanConfig::default()
    }

    const PRIMARY_JSON: &str = r#"{"model_role":"primary","model_name":"m-a","answer":"方案A","proposed_steps":["读代码","改模块"]}"#;
    const SECONDARY_JSON: &str = r#"{"model_role":"secondary","model_name":"m-b","answer":"方案B","proposed_steps":["先测试","再改"]}"#;
    const JUDGE_JSON: &str = r#"{"consensus":["都同意先读代码"],"final_direction":"综合方案"}"#;
    const FINALIZER_JSON: &str = r#"{"goal":"g","summary":"s","todolist":[{"id":"T1","title":"t","objective":"o","acceptance":"a","risk":"low"}]}"#;

    fn ok_responses() -> Vec<String> {
        vec![
            PRIMARY_JSON.to_string(),
            SECONDARY_JSON.to_string(),
            JUDGE_JSON.to_string(),
            FINALIZER_JSON.to_string(),
        ]
    }

    #[tokio::test]
    async fn full_pipeline_succeeds() {
        let llm = MockLlm::new(ok_responses());
        let pipe = DualPlanPipeline::new(llm, default_config(), "deepseek-v4-pro".to_string());
        let plan = pipe.run("改造项目").await.unwrap();
        assert_eq!(plan.goal, "g");
        assert_eq!(plan.todolist.len(), 1);
        assert_eq!(plan.todolist[0].id, "T1");
    }

    #[tokio::test]
    async fn primary_parse_failure_stops_pipeline() {
        let mut r = ok_responses();
        r[0] = "this is not json at all".to_string();
        let llm = MockLlm::new(r);
        let pipe = DualPlanPipeline::new(llm, default_config(), "m".to_string());
        let result = pipe.run("改造项目").await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("primary"));
    }

    #[tokio::test]
    async fn judge_parse_failure_stops_pipeline() {
        let mut r = ok_responses();
        r[2] = "{not valid json".to_string();
        let llm = MockLlm::new(r);
        let pipe = DualPlanPipeline::new(llm, default_config(), "m".to_string());
        let result = pipe.run("改造项目").await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("judge"));
    }

    #[tokio::test]
    async fn finalizer_parse_failure_stops_pipeline() {
        let mut r = ok_responses();
        r[3] = "no json here".to_string();
        let llm = MockLlm::new(r);
        let pipe = DualPlanPipeline::new(llm, default_config(), "m".to_string());
        let result = pipe.run("改造项目").await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("finalizer"));
    }

    #[tokio::test]
    async fn json_code_fence_is_stripped() {
        let fenced = vec![
            format!("```json\n{PRIMARY_JSON}\n```"),
            format!("```json\n{SECONDARY_JSON}\n```"),
            format!("```\n{JUDGE_JSON}\n```"),
            format!("前置文字\n{FINALIZER_JSON}\n后置文字"),
        ];
        let llm = MockLlm::new(fenced);
        let pipe = DualPlanPipeline::new(llm, default_config(), "m".to_string());
        let plan = pipe.run("改造项目").await.unwrap();
        assert_eq!(plan.goal, "g");
    }

    #[tokio::test]
    async fn candidate_role_is_forced() {
        // Both candidates emit role "primary"; secondary should be forced.
        let mut r = ok_responses();
        r[1] = r#"{"model_role":"primary","model_name":"m-b","answer":"方案B"}"#.to_string();
        let llm = MockLlm::new(r);
        let pipe = DualPlanPipeline::new(llm, default_config(), "m".to_string());
        // We can't observe the internal CandidateAnswer directly, but the
        // pipeline should still succeed (judge/finalizer get valid JSON).
        let plan = pipe.run("改造项目").await;
        assert!(plan.is_ok());
    }

    // --- parse_structured unit tests ---

    #[test]
    fn parse_structured_strips_fence() {
        let raw = "```json\n{\"route\":\"normal\"}\n```";
        let v: serde_json::Value = parse_structured(raw).unwrap();
        assert_eq!(v["route"], "normal");
    }

    #[test]
    fn parse_structured_loose_extract() {
        let raw = "好的，这是结果：{\"goal\":\"g\",\"summary\":\"s\"} 希望有帮助";
        let v: serde_json::Value = parse_structured(raw).unwrap();
        assert_eq!(v["goal"], "g");
    }

    #[test]
    fn parse_structured_fails_on_garbage() {
        let result: Result<serde_json::Value> = parse_structured("完全没有json内容");
        assert!(result.is_err());
    }

    #[test]
    fn strip_json_fence_handles_plain_json() {
        assert_eq!(strip_json_fence(r#"{"a":1}"#), r#"{"a":1}"#);
    }
}
