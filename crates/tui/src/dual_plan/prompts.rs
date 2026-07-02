//! Dual-Plan Auto MVP — prompt templates for each pipeline stage.
//!
//! Every prompt instructs the model to output a single JSON object matching the
//! corresponding schema in [`super::schemas`]. Prompts are intentionally
//! read-only: they never ask the model to call tools, write files, or run
//! commands. The model only produces planning text; execution power stays with
//! CodeWhale's existing plan executor.

// === Router ===

/// Prompt for the router model. The router decides whether a user input should
/// take the normal CodeWhale path or enter the dual-plan pipeline.
///
/// `rule_first` hint is embedded so the router model knows rule-based signals
/// have already been tried; it only runs when rules are inconclusive.
#[must_use]
pub fn router_prompt(user_input: &str) -> String {
    format!(
        r#"你是 CodeWhale 的任务路由器。

你的任务是判断用户输入应该走普通模式（normal），还是 dual-plan 模式（dual_plan）。

dual-plan 模式适用于：
1. 代码修改、项目改造、架构设计、调试修复、部署；
2. 多步骤任务；
3. 需要生成计划并执行；
4. 错误代价较高。

normal 模式适用于：
1. 简单问答、解释、翻译、润色；
2. 单步、低风险、无需生成执行计划。

只输出一个 JSON 对象，不要输出任何其他内容。格式如下：

{{
  "route": "normal | dual_plan",
  "task_type": "qa | execution",
  "risk_level": "low | medium | high",
  "reason": "判断原因（一句话）"
}}

用户输入：
{user_input}"#
    )
}

/// The JSON schema fragment the router is told to produce, useful for tests and
/// for the pipeline to validate the shape independently.
#[must_use]
pub fn router_schema_hint() -> &'static str {
    r#"{"route":"normal|dual_plan","task_type":"qa|execution","risk_level":"low|medium|high","reason":"..."}"#
}

// === Primary / Secondary ===

/// Shared body for the primary and secondary candidate prompts. `role_label`
/// distinguishes the two so the secondary is nudged toward an independent take.
fn candidate_prompt_body(user_task: &str, role_label: &str) -> String {
    format!(
        r#"你是 CodeWhale dual-plan 流程中的{role_label}方案生成模型。

你的任务：针对用户任务，产出一个结构化的候选方案。你只能生成方案文本，不能执行工具、不能修改文件、不能运行命令。

只输出一个 JSON 对象，不要输出任何其他内容。格式如下：

{{
  "model_role": "{role_role}",
  "model_name": "你的模型名",
  "answer": "对任务的方案概述",
  "assumptions": ["你做出的假设"],
  "proposed_steps": ["建议的步骤"],
  "risks": ["潜在风险"],
  "validation": ["如何验证方案正确"],
  "confidence": 0.0到1.0之间的置信度
}}

要求：
1. proposed_steps 应当是可执行的步骤，但不包含具体命令；
2. risks 要诚实列出，包括破坏性操作的风险；
3. confidence 为数字，可省略。

用户任务：
{user_task}"#,
        role_role = role_role_for(role_label)
    )
}

fn role_role_for(role_label: &str) -> &'static str {
    if role_label.contains("第二") {
        "secondary"
    } else {
        "primary"
    }
}

/// Prompt for the primary candidate model.
#[must_use]
pub fn primary_prompt(user_task: &str) -> String {
    candidate_prompt_body(user_task, "第一（primary）")
}

/// Prompt for the secondary candidate model. It is nudged to take an
/// independent angle rather than echoing the primary.
#[must_use]
pub fn secondary_prompt(user_task: &str) -> String {
    let mut p = candidate_prompt_body(user_task, "第二（secondary）");
    p.push_str("\n\n额外要求：请独立思考，尽量给出与第一方案不同的视角或补充，不要简单复述。");
    p
}

// === Judge ===

/// Prompt for the judge model. It compares the primary and secondary candidate
/// answers and produces a structured verdict.
#[must_use]
pub fn judge_prompt(user_task: &str, primary_json: &str, secondary_json: &str) -> String {
    format!(
        r#"你是 CodeWhale dual-plan 流程中的评审模型（judge）。

你的任务：比较第一方案和第二方案，输出结构化的评审结果。你只能比较方案，不能执行工具、不能修改文件、不能运行命令。

只输出一个 JSON 对象，不要输出任何其他内容。格式如下：

{{
  "consensus": ["两个方案一致的观点"],
  "conflicts": [
    {{
      "topic": "分歧主题",
      "primary_view": "第一方案的观点",
      "secondary_view": "第二方案的观点",
      "decision": "你采纳哪一方",
      "reason": "采纳原因"
    }}
  ],
  "unique_points": [
    {{
      "source": "primary | secondary",
      "point": "仅一方提到的要点",
      "usefulness": "该要点的有用程度"
    }}
  ],
  "missing_points": ["两个方案都遗漏的要点"],
  "risks": ["综合后的风险"],
  "final_direction": "综合后的最终方向（一段话）"
}}

所有数组字段可以省略或为空。

用户任务：
{user_task}

第一方案（primary）：
{primary_json}

第二方案（secondary）：
{secondary_json}"#
    )
}

// === Finalizer ===

/// Prompt for the finalizer model. It consumes the user task, both candidates,
/// and the judge verdict to produce the final `FinalExecutionPlan`.
#[must_use]
pub fn finalizer_prompt(
    user_task: &str,
    primary_json: &str,
    secondary_json: &str,
    judge_json: &str,
) -> String {
    format!(
        r#"你是 CodeWhale dual-plan 流程中的最终计划生成模型（finalizer）。

你的任务：综合第一方案、第二方案和评审结果，产出一份最终执行计划。你只能生成计划，不能执行工具、不能修改文件、不能运行命令。

只输出一个 JSON 对象，不要输出任何其他内容。格式如下：

{{
  "goal": "计划目标",
  "summary": "计划摘要",
  "todolist": [
    {{
      "id": "T1",
      "title": "步骤标题",
      "objective": "该步骤的目标",
      "context": "该步骤的背景（可省略）",
      "target_files": ["涉及的目标文件"],
      "allowed_actions": ["允许的动作类型"],
      "acceptance": "该步骤的验收标准",
      "validation_commands": ["验证命令"],
      "risk": "low | medium | high",
      "requires_confirmation": true或false,
      "status": "pending"
    }}
  ],
  "execution_policy": {{
    "auto_execute": false,
    "stop_on_error": true,
    "require_confirmation_for_high_risk": true
  }}
}}

关键安全要求：
1. auto_execute 必须为 false；
2. 任何 risk=high 的步骤，requires_confirmation 必须为 true；
3. stop_on_error 必须为 true；
4. todolist 至少包含一个步骤；
5. 每个步骤的 id 唯一（T1、T2、…）。

用户任务：
{user_task}

第一方案（primary）：
{primary_json}

第二方案（secondary）：
{secondary_json}

评审结果（judge）：
{judge_json}"#
    )
}

// === Schema-name constants (for logging / diagnostics) ===

/// Human-readable name of the router output schema.
pub const ROUTER_SCHEMA_NAME: &str = "RouteDecision";
/// Human-readable name of the candidate output schema.
pub const CANDIDATE_SCHEMA_NAME: &str = "CandidateAnswer";
/// Human-readable name of the judge output schema.
pub const JUDGE_SCHEMA_NAME: &str = "JudgeResult";
/// Human-readable name of the finalizer output schema.
pub const FINALIZER_SCHEMA_NAME: &str = "FinalExecutionPlan";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_prompt_contains_user_input_and_json_shape() {
        let p = router_prompt("改造 CodeWhale 加入双模型验证");
        assert!(p.contains("改造 CodeWhale 加入双模型验证"));
        assert!(p.contains("\"route\""));
        assert!(p.contains("dual_plan"));
        assert!(p.contains("normal"));
    }

    #[test]
    fn primary_prompt_uses_primary_role() {
        let p = primary_prompt("做某事");
        assert!(p.contains("\"model_role\": \"primary\""));
    }

    #[test]
    fn secondary_prompt_uses_secondary_role_and_independence_hint() {
        let p = secondary_prompt("做某事");
        assert!(p.contains("\"model_role\": \"secondary\""));
        assert!(p.contains("独立思考"));
    }

    #[test]
    fn judge_prompt_embeds_both_candidates() {
        let p = judge_prompt("任务", "{\"a\":1}", "{\"b\":2}");
        assert!(p.contains("{\"a\":1}"));
        assert!(p.contains("{\"b\":2}"));
        assert!(p.contains("conflicts"));
    }

    #[test]
    fn finalizer_prompt_embeds_all_three_inputs() {
        let p = finalizer_prompt("任务", "{\"a\":1}", "{\"b\":2}", "{\"c\":3}");
        assert!(p.contains("{\"a\":1}"));
        assert!(p.contains("{\"b\":2}"));
        assert!(p.contains("{\"c\":3}"));
        assert!(p.contains("auto_execute"));
        assert!(p.contains("requires_confirmation"));
    }

    #[test]
    fn router_schema_hint_is_valid_json_shape() {
        let hint = router_schema_hint();
        assert!(hint.contains("route"));
        assert!(hint.contains("risk_level"));
    }
}
