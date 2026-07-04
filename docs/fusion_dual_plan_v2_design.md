# Dual-Plan V2 设计文档 —— 收敛版

> 基于 `feature/dual-plan-auto-mvp` 分支现状，规划 v2 迭代。V2 在 v1 MVP
> 基础上收敛范围：不做跨 provider 多 client，不做 ProviderClientPool 抽象，
> 专注于同一 API endpoint 下的模型自由选择、Router 自动接入、Judge
> 分析展示和 stage 级容错。

---

## 1. 当前 v1 调用链路

```
用户输入
  │
  ├─ /dual-plan <task>  (显式命令，唯一入口)
  │
  └─ [将来] Router 自动路由 ─→ normal 模式 (当前未接入)

DualPlanRun (ui.rs:7827)
  │
  ├─ DeepSeekClient::new(config)       ← 单一 provider 客户端
  │     (api_key, base_url, api_provider 均来自当前会话配置)
  │
  └─ DualPlanPipeline<DeepSeekClient>
       │
       ├─ call_primary(model)          ← 同一 client，仅 model 名不同
       ├─ call_secondary(model)        ← tokio::try_join!
       ├─ call_judge(model)
       └─ call_finalizer(model)
            │
            └─ DualPlanLlm::complete()  → DeepSeekClient::dual_plan_complete()
                                            → POST {base_url}/chat/completions

DualPlanEvent::Completed
  │
  ├─ render_plan() → 显示 FinalExecutionPlan (仅展示最终计划)
  └─ [用户确认] DualPlanConfirm
       ├─ plan_adapter::to_update_plan_args()
       ├─ PlanState::update()
       ├─ Op::InjectDualPlan (engine 同步)
       └─ PlanPromptView → 用户选 1 (Agent) / 2 (Yolo) → 执行
```

### 关键细节

- **`DualPlanLlm` trait** (`pipeline.rs:41`)：抽象的 single-shot non-streaming LLM 调用接口；当前唯一实现是 `DeepSeekClient`
- **`DualPlanPipeline<L: DualPlanLlm>`** (`pipeline.rs:56`)：泛型于 LLM 实现
- **Stage model 解析** (`config.rs:133`)：`resolve_model()` 从 `[dual_plan]` 配置中查找 primary/secondary/judge/finalizer 各自的 model 名，未设置时回退到 session model
- **Router** (`router.rs`)：纯规则实现；`router_model` seam 保留但未接入
- **UI 线程** (`ui.rs:7842`)：`DualPlanRun` handler 中创建独立 `DeepSeekClient` 实例

---

## 2. v1 限制

### 2.1 Judge 中间结果不可见

- `render_plan()` 只输出 `FinalExecutionPlan`（finalizer 的最终产物）
- primary / secondary / judge 的中间结果是内部状态，用户完全看不到
- 用户无法了解两个模型的差异、judge 的裁判理由、finalizer 的取舍依据
- **影响**：用户对计划质量缺乏直观判断，难以决定是否采纳

### 2.2 Router 未接入实际输入

- `mode = "auto"` 时规则未命中的输入走 `normal` 保守路径
- `router_model` 字段保留但从未调用
- 当前只有 `/dual-plan <task>` 显式命令能触发 pipeline

### 2.3 无 stage 级超时 / 重试

- 一个全局 `timeout_seconds` (默认 60s) 应用于所有 4 个 stage
- `primary` + `secondary` 使用 `tokio::try_join!`，但无单分支超时
- 任一 stage 失败 → 整个 pipeline 返回 `Err`，无重试或降级

### 2.4 无运行时模型选择

- 每个 stage 的 model 只能在 `config.toml` 的 `[dual_plan]` 表中静态配置
- 无法在会话中运行时切换模型（如从 `deepseek-v4-flash` 换到
  `deepseek-v4-pro`）
- 修改模型需要编辑配置文件并重启或 `/reload`

### 2.5 PlanAdapter 结构化信息丢失

- `PlanItemArg.step` 是单字符串，`TodoStep` 的 objective / acceptance / risk
  等字段被展平为文本
- 展平后 plan executor 无法按字段做策略判断

### 2.6 模型调用耦合

- `DualPlanLlm` trait 仅被 `DeepSeekClient` 实现
- 所有 stage 必须使用同一个 `DeepSeekClient` 实例（即同一个 `api_key` +
  `base_url`）
- 无法在同一 provider 的不同 endpoint（如 vLLM 和 DeepSeek API）之间切换

---

## 3. v2 目标架构

```
                    ┌────────────────────────────────────┐
                    │          Input Router                │
                    │   规则优先 + deepseek-v4-flash 兜底   │
                    └──────────────┬─────────────────────┘
                                   │ dual_plan
                                   ▼
                    ┌────────────────────────────────────┐
                    │        用户选择弹窗                  │
                    │  1) 使用 Dual-Plan 生成执行计划 (推荐)│
                    │  2) 普通 Agent 直接执行              │
                    └──────────────┬─────────────────────┘
                                   │ 选择 1
                                   ▼
           ┌──────────────────────────────────────────┐
           │         DualPlanPipeline                   │
           │  (同一 API endpoint, 不同 model 名)        │
           │                                            │
           │  call_primary(primary_model)               │
           │  call_secondary(secondary_model)           │
           │  call_judge(judge_model)                   │
           │  call_finalizer(finalizer_model)            │
           └──────────────────┬───────────────────────┘
                              │
           ┌──────────────────┼───────────────────────┐
           │                  ▼                        │
           │  ┌───────────────────────────────────┐   │
           │  │      Judge 分析展示 (Phase 1)      │   │
           │  │  · 共同点 (consensus)              │   │
           │  │  · 分歧点 (conflicts)              │   │
           │  │  · 盲点 (missing_points)           │   │
           │  │  · 独到观点 (unique_points)        │   │
           │  │  · finalizer 采纳理由              │   │
           │  └──────────────┬────────────────────┘   │
           │                 │                         │
           │                 ▼                         │
           │       FinalExecutionPlan                  │
           └─────────────────┬─────────────────────────┘
                             │
                             ▼
                  PlanAdapter → PlanState
                             │
                             ▼
         PlanPromptView → 用户选 1 (Agent) / 2 (Yolo)
                             │
                             ▼
                  Agent 或 Yolo 模式执行
```

### 3.1 设计原则

1. **流水线是计划增强器，不是执行器** — 保持 v1 定位，v2 增强透明度和可用性
2. **API endpoint 唯一** — 所有 stage 共享同一个 `api_key` + `base_url`，
   仅 model 名可选不同
3. **用户可见中间结果** — Judge 分析必须展示，让用户理解决策依据
4. **自动路由须可中断** — Router 命中后给用户选择权，而非静默进入 pipeline
5. **渐进增强** — 4 个阶段独立可发布，无跨阶段依赖
6. **向后兼容** — 现有 `[dual_plan]` 配置和 `/dual-plan <task>` 命令不变

### 3.2 与 v1 的差异

| v1 MVP | v2 收敛版 |
|--------|-----------|
| 仅显示最终计划 | Phase 1: 展示 Judge 分析面板 |
| 配置文件静态指定 model | Phase 2: `/dual-plan models` 运行时选择 |
| `/dual-plan <task>` 唯一入口 | Phase 3: 自动 Router + 用户选择弹窗 |
| 无容错 | Phase 4: stage 级 timeout / retry / fallback |
| 未列入 scope: 跨 provider、ProviderClientPool、LlmHubClient | |

---

## 4. 普通输入 Router 自动接入（Phase 3）

### 4.1 路由决策流程

```
用户发送普通输入 (非 / 命令)
  │
  ├─ 1. 规则匹配 (关键字，优先级: 高风险 > dual-plan > normal)
  │      │
  │      ├─ 命中高风险/dual-plan 关键词 → dual_plan (弹窗确认)
  │      ├─ 命中 normal 关键词         → normal
  │      └─ 未命中                     → 进入 LLM 兜底
  │
  ├─ 2. LLM 兜底 (deepseek-v4-flash router model)
  │      耗时约 1-2s，分析输入复杂度
  │      ├─ 复杂任务 → dual_plan (弹窗确认)
  │      └─ 简单问答 → normal
  │
  ├─ 3. 路由结果处理
  │      ├─ normal → 正常 Agent 处理 (不阻塞)
  │      └─ dual_plan → 弹出用户选择弹窗
  │
  └─ 4. 用户选择弹窗
         1) 使用 Dual-Plan 生成执行计划  → 异步启动 DualPlanRun(user_input)
         2) 普通 Agent 直接执行          → 正常 Agent 处理
```

### 4.2 规则定义（当前已有 + 扩展）

```rust
// 高风险 — 强烈建议 dual-plan，弹窗确认。
// 用户仍可选择普通 Agent，但弹窗中会提示风险。
const HIGH_RISK_KEYWORDS: &[&str] = &[
    "删除", "覆盖", "迁移数据库", "reset", "rm -rf",
    "生产环境", "密钥", "token", "权限", "清空", "重置",
    "drop table", "DROP TABLE", "truncate",
];

// dual-plan 触发 — 架构设计、复杂重构、多文件改造
const DUAL_PLAN_KEYWORDS: &[&str] = &[
    "改造", "实现", "重构", "修复", "部署", "接入", "集成",
    "开发", "搭建", "修改代码", "改代码", "执行", "架构",
    "技术方案", "agent 框架", "plan 模式", "goal 模式",
    "迁移", "配置变更", "重写", "overhaul",
];

// normal — 简单问答、解释、翻译、润色
const NORMAL_KEYWORDS: &[&str] = &[
    "是什么", "什么意思", "解释一下", "区别是什么",
    "为什么", "翻译", "润色", "总结",
];
```

### 4.3 LLM 兜底逻辑

规则未命中时，调用 `deepseek-v4-flash` 以 router prompt 做二分类：

- **输入**：用户原始文本 + 系统 router prompt（"判断应走 normal 还是
  dual_plan"）
- **输出**：`RouteDecision` JSON（`route`、`task_type`、`risk_level`、`reason`）
- **失败降级**：LLM 调用失败 → 保守走 `normal`（不阻塞用户）
- **超时**：3s（与 pipeline 的 60s 独立）

### 4.4 用户选择弹窗

当 Router 判定为 `dual_plan` 时，不立即进入 pipeline。先展示弹窗：

- **高风险命中**（`risk_level == High`）：
  ```
  ┌──────────────────────────────────────────────────┐
  │  ⚠ 高风险操作                                     │
  │                                                    │
  │  您的输入涉及高风险操作 (原因: "删除配置文件")。    │
  │  强烈建议使用 Dual-Plan 双模型验证生成安全的执行计划。│
  │                                                    │
  │  1) 使用 Dual-Plan 生成执行计划 (强烈推荐)          │
  │  2) 普通 Agent 直接执行 (不推荐，请注意风险)        │
  └──────────────────────────────────────────────────┘
  ```

- **普通复杂任务**（`risk_level != High`）：
  ```
  ┌────────────────────────────────────────────────┐
  │  Dual-Plan 建议                                  │
  │                                                  │
  │  您的输入涉及复杂任务 (原因: 命中关键词"重构")。  │
  │  是否使用 Dual-Plan 双模型验证生成执行计划？       │
  │                                                  │
  │  1) 使用 Dual-Plan 生成执行计划 (推荐)            │
  │  2) 普通 Agent 直接执行                           │
  └────────────────────────────────────────────────┘
  ```

- 选 1 → 异步启动 `DualPlanRun`，task 文本即为用户原始输入，无需再次输入
  `/dual-plan <task>`
- 选 2 → 正常 Agent 模式处理（等同于 Router 判定为 normal）
- **每次弹窗确认**：不设置 `dont_ask_session` 选项，每次 Router 判定为
  `dual_plan` 都弹窗让用户选择

### 4.5 路由注入点

普通用户消息提交路径（非 `/` slash 命令的 `SendMessage` / submit path）
到达时，调用 `Router::route(input)` 判定。推荐复用已有的 `dual_plan_tx`
通道和 `DualPlanRun` handler。注意不要拦截 slash 命令
（`execute_command_input` 路径是 slash 命令的专用入口，自动 Router 应该接在它
**之前**的普通消息路径上）。

---

## 5. 模型选择命令设计（Phase 2）

### 5.1 命令格式

```bash
# 查看当前各 stage 使用的模型
/dual-plan models

# 设置 primary 和 secondary 模型（session-local，仅当次会话生效）
/dual-plan models <primary_model> <secondary_model>

# 完整设置 — 所有 4 个 stage
/dual-plan models <primary_model> <secondary_model> \
    --judge <judge_model> --finalizer <finalizer_model>

# 简写 — 仅覆盖部分 stage
/dual-plan models --primary deepseek-v4-pro
/dual-plan models --judge deepseek-v4-pro --finalizer deepseek-v4-flash

# 持久化 — 加 --save 写入 config.toml
/dual-plan models <primary_model> <secondary_model> --save
/dual-plan models --judge <judge_model> --finalizer <finalizer_model> --save
```

### 5.2 行为

- **session-local 默认**：不带 `--save` 时，修改仅当次会话生效。设置后立即写入
  内存 `DualPlanConfig`（`ui.rs` 中的 `dp_config`），不修改 `config.toml`
- **`--save` 持久化**：加 `--save` 标志时将当前配置写入 `config.toml` 的
  `[dual_plan]` 段。下次启动时读取为初始值
- **即时生效**：下一次 `/dual-plan <task>` 或 Router 自动触发时使用新模型
- **模型验证**：运行时不做预验证。模型不存在时（API 返回 4xx），为配置错误，
  **直接失败并提示用户使用 `/dual-plan models` 修正**，不进入 retry 循环
- **不设计 preset**：没有模型预设组合；用户每次显式指定模型名
- **fallback**：未指定的 stage 保持上次设置的值，初始值从 `config.toml` 读
  取

### 5.3 示例

```
用户> /dual-plan models
      当前 dual-plan 模型 (session-local)：
        primary:   deepseek-v4-flash
        secondary: deepseek-v4-pro
        judge:     deepseek-v4-pro
        finalizer: deepseek-v4-flash
      (所有 stage 均使用当前 API endpoint)

用户> /dual-plan models deepseek-v4-flash deepseek-v4-pro
      已更新 (session-local)：
        primary:   deepseek-v4-flash
        secondary: deepseek-v4-pro

用户> /dual-plan models deepseek-v4-pro deepseek-v4-pro \
        --judge deepseek-v4-flash --finalizer deepseek-v4-flash --save
      已更新并持久化：
        primary:   deepseek-v4-pro
        secondary: deepseek-v4-pro
        judge:     deepseek-v4-flash
        finalizer: deepseek-v4-flash
```

### 5.4 与 `config.toml` 的关系

- `config.toml` 中的 `[dual_plan]` 字段保留作为**初始默认值**
- 运行时 `/dual-plan models`（不带 `--save`）覆盖内存中的值，不影响
  `config.toml`
- `--save` 将当前内存值写入 `config.toml`
- `/dual-plan <task>` 和自动 Router 触发的 pipeline 均使用最后一次
  `/dual-plan models` 设置的值

---

## 6. 同一 endpoint 下的模型自由选择

### 6.1 设计决策

| 决策 | 说明 |
|------|------|
| **不跨 provider** | 不使用多个 API key / base_url。所有 LLM 调用共享同一 endpoint |
| **不做 LlmHubClient** | 不引入新的 LLM 抽象层。继续使用 `DeepSeekClient` + `DualPlanLlm` trait |
| **不做 ProviderClientPool** | 无需多客户端池，只有一个 `DeepSeekClient` 实例 |
| **模型名自由组合** | primary、secondary、judge、finalizer 可各指定不同的 model 名 |

### 6.2 实现方式

```rust
// DualPlanPipeline 中按 stage 使用不同 model 名
// 但共享同一个 DeepSeekClient 实例（api_key/base_url 相同）

let pipe = DualPlanPipeline::new(client, dp_config, session_model);

// call_primary 使用 dp_config.primary_model (或 session_model fallback)
// call_secondary 使用 dp_config.secondary_model
// call_judge 使用 dp_config.judge_model
// call_finalizer 使用 dp_config.finalizer_model
// router 使用 "deepseek-v4-flash" (硬编码)
```

### 6.3 适用场景

| 场景 | 模型组合示例 |
|------|-------------|
| 快速方案 + 深入评审 | primary: `deepseek-v4-flash`, secondary: `deepseek-v4-pro`, judge: `deepseek-v4-pro` |
| 全量高质量 | 全部使用 `deepseek-v4-pro` |
| 经济模式 | primary: `deepseek-v4-flash`, secondary: `deepseek-v4-flash`, judge: `deepseek-v4-pro` |
| 本地模型 | 全部使用 `local-model`（如 `Qwen-72B` 通过 vLLM endpoint） |

---

## 7. 风险点

### 7.1 延迟

| Phase | 新增 LLM 调用 | 估计延迟增量 |
|-------|--------------|-------------|
| Phase 3: Router LLM 兜底 | 1 次 (deepseek-v4-flash) | +1-2s |
| Phase 4: 每 stage retry | 0-N 次 (取决于失败) | ~T per retry |
| 总计（正常路径） | router + 4 stage | ~8-15s |

**缓解措施：**
- Router LLM 使用 `deepseek-v4-flash`（fast model），超时 3s
- `primary` + `secondary` 并行（`try_join!`）
- Phase 4 中 retry 仅对 transient 错误（5xx、网络超时），不针对 4xx 配置错误

### 7.2 Router 误判

- LLM 兜底可能将简单问题错判为 dual_plan（增加不必要延迟）
- 规则字典可能漏掉新的复杂场景（走 LLM 兜底，但 LLM 也可能误判）

**缓解措施：**
- 用户选择弹窗让用户在 pipeline 前中断
- 规则字典持续更新
- 每次弹窗确认，不静默绕过

### 7.3 部分 stage 失败

- 任一 stage 失败 → v1 整个 pipeline 返回 Err
- v2 Phase 4 引入 retry + fallback

**V2 降级策略：**
- `fallback_strategy = "abort"`（默认）：任一 stage 失败 → 返回 Err
- `fallback_strategy = "primary_only"`：secondary/judge 失败时只用 primary
  方案
- `best_effort` 策略为**后续增强**：v2 初版先完成 abort 和 primary_only，
  待验证后评估是否引入

### 7.4 模型名错误

- `/dual-plan models` 接受任意模型名字符串，不作预验证
- 调用时按 HTTP 状态码分类处理：
  - **4xx（400/404 invalid model）**：配置错误，**立即失败**，提示用户使用
    `/dual-plan models` 修正模型名。**不进入 retry** — 重试不会改变结果
  - **5xx / timeout / network error**：transient 错误，进入 Phase 4 的 retry
    逻辑

---

## 8. 测试计划

### Phase 1: Judge 分析展示

| 测试 | 说明 |
|------|------|
| `render_judge_analysis` 包含所有字段 | consensus、conflicts、unique_points、missing_points、risks、final_direction |
| finalizer 采纳理由展示 | 确保 `render_plan` 同时显示 judge 分析和最终计划 |
| 空字段不 panic | partial JudgeResult (consensus 为空等) 正常渲染 |
| 历史面板布局 | Judge 分析 + 最终计划在同一消息中 |

### Phase 2: 模型选择命令

| 测试 | 说明 |
|------|------|
| `/dual-plan models` 输出当前配置 | 4 个 stage 的模型名 |
| `/dual-plan models a b` 设置成功 | session-local 生效 |
| `/dual-plan models a b --judge c --finalizer d` 设置成功 | 全部 4 个 stage |
| `--save` 持久化 | 设置后重启会话验证 config.toml 写入 |
| 无效命令格式 | 缺少参数时返回错误提示 |

### Phase 3: Router 自动接入

| 测试 | 说明 |
|------|------|
| 规则命中 → dual_plan 弹窗 | "重构认证模块" → dual_plan + 弹窗 |
| 规则命中 → normal | "rust 是什么" → normal |
| 高风险命中 → 带风险提示弹窗 | "删除 config" → 弹窗带 ⚠ 风险提示 |
| 规则未命中 → LLM 兜底 | 返回 dual_plan 时用户弹窗出现 |
| LLM 兜底失败 → normal | 网络错误/超时时不阻塞用户 |
| 用户选 1 → DualPlanRun | 弹窗选"使用 Dual-Plan" → pipeline 启动 |
| 用户选 2 → normal | 弹窗选"Agent 直接执行" → 正常 Agent |
| 路由不拦截 / 命令 | `/dual-plan`、`/help` 等仍正常处理 |
| 普通消息路径触发 | 确认 Router 接在非 slash 的 SendMessage 入口 |

### Phase 4: 超时/重试/降级

| 测试 | 说明 |
|------|------|
| primary 超时 → secondary 继续 | `try_join!` 带 per-branch timeout |
| 5xx → retry 1 次 | transient 错误重试 |
| 4xx (invalid model) → 立即失败 | 不进入 retry，提示检查模型名 |
| judge 失败 + fallback=primary_only | 直接使用 primary 方案 |
| 所有 retry 耗尽 → 展示可用结果 | abort 模式 |

---

## 9. 分阶段实施步骤

```
Phase 1: Judge 分析展示          ─── 2-3 天
Phase 2: 模型选择命令            ─── 2-3 天
Phase 3: Router 自动接入         ─── 3-4 天
Phase 4: 超时 / 重试 / 降级      ─── 2-3 天
                              ─────────
                     合计      约 9-13 天
```

各 Phase 独立可发布，无强制先后依赖。推荐按 1→2→3→4 顺序实施。

### Phase 1 — Judge 分析展示（估时：2-3 天）

**目标**：用户确认前能看到 primary / secondary / judge 的完整分析

```
改动范围：dual_plan/pipeline.rs (render 函数), tui/ui.rs (render_plan 调用)
```

1. **新增 `render_judge_analysis()`** — 渲染 `JudgeResult` 为人类可读文本
   - 共同点 (consensus) · 分歧点 (conflicts) · 盲点 (missing_points)
   - Primary 独到观点 (unique_points primary)
   - Secondary 独到观点 (unique_points secondary)
   - Finalizer 采纳理由 (final_direction)

2. **修改 `render_plan()`** — 在 FinalExecutionPlan 之前插入 Judge 分析

3. **UI 布局调整** — 确保在同一消息中展示，清晰的视觉分隔

### Phase 2 — 模型选择命令（估时：2-3 天）

**目标**：运行时通过 `/dual-plan models` 切换各 stage 模型

```
改动范围：commands/.../dual_plan.rs, dual_plan/config.rs, tui/ui.rs
```

1. **命令解析** — 扩展 `dual_plan_action()` 处理 `models` 子命令
2. **session-local 更新** — 写入内存 `DualPlanConfig`（不修改 `config.toml`）
3. **`--save` 持久化** — 按需写入 `config.toml` 的 `[dual_plan]` 段
4. **查看当前配置** — `/dual-plan models` 无参数时输出 4 个 stage 的模型名

### Phase 3 — Router 自动接入（估时：3-4 天）

**目标**：普通输入也能触发 dual-plan，用户有选择权

```
改动范围：router.rs, ui.rs (普通消息提交路径/SendMessage),
         dual_plan/prompts.rs
```

1. **Router LLM seam 接入**（router.rs）
   - 为 `Router` 添加 `async fn route_with_llm(&self, input, client)`
   - 调用 `deepseek-v4-flash` 获取 `RouteDecision`
   - 失败时保守返回 `normal`

2. **路由注入**（ui.rs 普通消息路径，非 slash 命令路径）
   - 用户发送普通消息（非 `/` 命令）时调用 `Router::route()`
   - `Route::DualPlan` → 弹出用户选择弹窗
   - `Route::Normal` → 正常 Agent 处理

3. **用户选择弹窗** — 新 `ModalKind` 或复用 `PlanPromptView` 模式
   - 高风险命中时弹窗带 ⚠ 提示
   - 选 1 → 直接使用原始输入作为 DualPlanRun task
   - 选 2 → 正常 Agent 处理
   - 每次弹窗确认，不设置跳过选项

### Phase 4 — 超时 / 重试 / 降级（估时：2-3 天）

**目标**：Pipeline 容错能力

```
改动范围：dual_plan/pipeline.rs, dual_plan/config.rs
```

1. **per-stage timeout** — `try_join!` 每个分支包裹 `tokio::time::timeout`
2. **stage 级重试** — 仅对 5xx / 网络超时 transient 错误重试 1 次；
   4xx（含 invalid model）立即失败
3. **降级策略** — `fallback_strategy = "abort" | "primary_only"`
4. **错误消息展示** — `render_plan()` 中展示失败的 stage 信息

---

## 附录 A：v1 组件清单

| 文件 | 主要类型 | 行数 | 说明 |
|------|----------|------|------|
| `dual_plan/mod.rs` | — | 19 | 模块声明 |
| `dual_plan/config.rs` | `DualPlanConfig`, `DualPlanMode`, `DualPlanStage` | 232 | 配置表结构与默认值 |
| `dual_plan/schemas.rs` | `RouteDecision`, `CandidateAnswer`, `JudgeResult`, `FinalExecutionPlan`, `TodoStep`, `ExecutionPolicy` | 453 | 全部结构化 schema |
| `dual_plan/prompts.rs` | `router_prompt`, `primary/secondary/judge/finalizer_prompt` | 285 | 中文 prompt 模板 |
| `dual_plan/router.rs` | `Router` | 333 | 关键字规则路由 + router_model seam |
| `dual_plan/pipeline.rs` | `DualPlanPipeline<L>`, `DualPlanLlm`, `MockLlm`, `parse_structured` | 484 | 流水线编排 + 测试 mock |
| `dual_plan/plan_adapter.rs` | `to_update_plan_args` | 329 | FinalExecutionPlan → UpdatePlanArgs |
| `commands/.../dual_plan.rs` | `dual_plan_action` | 118 | `/dual-plan` 命令处理 |
| `tui/ui.rs` | `DualPlanEvent`, handlers | ~150 | UI 事件循环集成 |
| `client.rs` | `DeepSeekClient::dual_plan_complete` | ~30 | DualPlanLlm 实现 |
| `core/ops.rs` | `Op::InjectDualPlan` | 1 变体 | 引擎操作定义 |
| `core/engine.rs` | handler | ~15 | 引擎端处理 |
| `config.rs` | `Config::dual_plan` | ~5 | 顶层配置字段 |

## 附录 B：术语表

| 术语 | 说明 |
|------|------|
| **Stage** | pipeline 中的一个步骤：primary、secondary、judge、finalizer、router |
| **Router** | 决定用户输入走 normal 还是 dual-plan 路径的分类器 |
| **PlanAdapter** | 将 `FinalExecutionPlan` 转换为 `PlanState` 可接受的 `UpdatePlanArgs` |
| **Judge 分析** | Phase 1 新增：primary 和 secondary 方案的差异/共识/盲点展示 |
| **同一 endpoint** | 所有 LLM 调用使用相同的 `api_key` + `base_url`，仅 model 名可变 |
