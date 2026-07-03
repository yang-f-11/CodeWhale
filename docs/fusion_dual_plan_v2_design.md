# Dual-Plan V2 设计文档 —— 多模型融合计划流水线

> 基于 `feature/dual-plan-auto-mvp` 分支现状，规划从 v1 MVP 到 v2 生产级
> 多模型融合流水线的演进路径。

---

## 1. 当前 v1 调用链路

```
用户输入
  │
  ├─ /dual-plan <task>  (显式命令)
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
  ├─ render_plan() → 显示给用户
  └─ [用户确认] DualPlanConfirm
       ├─ plan_adapter::to_update_plan_args()
       ├─ PlanState::update()
       ├─ Op::InjectDualPlan (engine 同步)
       └─ AppMode::Plan + PlanPromptView
```

### 关键细节

- **`DualPlanLlm` trait** (`pipeline.rs:41`)：抽象的 single-shot non-streaming LLM 调用接口；当前唯一实现是 `DeepSeekClient`
- **`DualPlanPipeline<L: DualPlanLlm>`** (`pipeline.rs:56`)：泛型于 LLM 实现，但运行时只构造 `DualPlanPipeline<DeepSeekClient>`
- **Stage model 解析** (`config.rs:133`)：`resolve_model()` 从 `[dual_plan]` 配置中查找 primary/secondary/judge/finalizer 各自的 model 名，未设置时回退到 session model
- **Router** (`router.rs`)：纯规则实现；`router_model` seam 保留但未接入，规则未命中时保守返回 `normal`
- **UI 线程** (`ui.rs:7842`)：`DualPlanRun` handler 中使用 `DeepSeekClient::new(config)` 创建客户端——这是一个**全新的独立客户端实例**，与 engine 持有的实例无关

---

## 2. v1 限制

### 2.1 单一 provider / 单一客户端

所有 pipeline stage（primary / secondary / judge / finalizer）共享同一个
`DeepSeekClient` 实例。这意味着：

- **同一组 `api_key` + `base_url` + `api_provider`**
- 无法让 primary 用 `deepseek-chat`、secondary 用 `claude-sonnet`
- 无法让 judge 用本地 `vllm`、finalizer 用 `gpt-4o`
- `DualPlanLlm::complete(model, ...)` 中的 `model` 只是模型名字符串，所有请求仍发往同一个 API endpoint

### 2.2 Router 未接入实际用户输入

- `mode = "auto"` 时规则未命中的输入走 `normal` 保守路径
- `router_model` 字段保留但从未调用
- 当前只有 `/dual-plan <task>` 显式命令能触发 pipeline
- 无 A/B 测试 / 灰度切换能力

### 2.3 无跨 stage 超时隔离

- 一个全局 `timeout_seconds` (默认 60s) 应用于所有 4 个 stage
- `primary` + `secondary` 使用 `tokio::try_join!`，但无单分支超时：
  如果一个分支 hang 住，整个 pipeline 在 60s 后才能超时
- 无法为 `judge`/`finalizer` 设置不同的超时

### 2.4 无 stage 级 temperature 覆盖

- 一个全局 `temperature` (默认 0.2) 用于 primary/secondary/judge/finalizer
- router 有独立的 `router_temperature` (默认 0.0)，但 router_model 未接入
- 无法为 primary 设置高 temperature 以增加多样性，同时保持 judge 低 temperature

### 2.5 PlanAdapter 结构化信息丢失

- `PlanItemArg.step` 是单字符串，TodoStep 的 objective / acceptance / risk /
  target_files / validation_commands 被展平为文本（`plan_adapter.rs:90`）
- 展平后 plan executor 无法按字段做策略判断（例如：高风险步骤的确认提示只能靠文本解析）

### 2.6 DualPlanLlm 与 DeepSeekClient 耦合

- `DualPlanLlm` trait 实际上只被 `DeepSeekClient` 实现
- 已有的 `LlmClient` trait (`llm_client/mod.rs`) 抽象级别更高（支持 streaming、tool calls），但 pipeline 未使用
- 测试中使用的 `MockLlm` 在生产中无对应

### 2.7 无错误恢复 / 降级

- 任一 stage 解析失败 → 整个 pipeline 返回 `Err`，无重试或降级
- 无 fallback 模型链（primary 调用失败不会自动用 secondary 的模型重试）
- 结果无法增量展示给用户（必须等全部 4 个 stage 完成）

---

## 3. v2 目标架构

```
                   ┌─────────────────────────────────┐
                   │         Input Router             │
                   │  (规则 + router_model LLM 兜底)   │
                   └──────────┬──────────────────────┘
                              │ dual_plan
                              ▼
  ┌───────────────────────────────────────────────────┐
  │              LLM Hub (Multi-Provider)              │
  │                                                    │
  │  ┌──────────┐  ┌──────────┐  ┌──────────┐         │
  │  │ Provider │  │ Provider │  │ Provider │  ...     │
  │  │   A      │  │   B      │  │   C      │         │
  │  │ (DeepSeek)│  │(Anthropic)│  │(vLLM)   │         │
  │  └──────────┘  └──────────┘  └──────────┘         │
  └────────────────────┬──────────────────────────────┘
                       │
          ┌────────────┼────────────┐
          │            │            │
          ▼            ▼            ▼
   call_primary   call_secondary  call_judge  call_finalizer
   (Provider A)   (Provider B)   (Provider A) (Provider C)
          │            │            │            │
          └────────────┴─────┬──────┴────────────┘
                             │
                             ▼
                    FinalExecutionPlan
                             │
                             ▼
                  PlanAdapter → PlanState
                             │
                             ▼
                   PlanPromptView → 用户确认
                             │
                             ▼
                  AppMode::Plan 执行
```

### 3.1 设计原则

1. **流水线是计划增强器，不是执行器** — 保持 v1 核心定位，v2 只增强计划质量
2. **Provider 可组合** — 每个 stage 可独立指定 provider + model
3. **渐进增强** — v2 分阶段落地，每阶段可独立发布
4. **向后兼容** — 现有 `[dual_plan]` 配置表结构不破坏性变更

---

## 4. 普通输入 Router 自动接入方案

### 4.1 当前状态

```rust
// router.rs 中 auto 模式的兜底
DualPlanMode::Auto => {
    if self.config.rule_first {
        if let Some(decision) = self.route_by_rules(user_input) {
            return decision;
        }
    }
    // seam: 返回保守 normal
    normal_decision("规则未命中，router_model 兜底待阶段 5 接入")
}
```

### 4.2 V2 设计方案

```
用户输入 (SendMessage)
  │
  ├─ route = normal  → 正常 CodeWhale Agent 处理
  │
  └─ route = dual_plan → 进入 DualPlanRun
       │
       ├─ pipeline.run() 异步执行
       └─ 结果通过 DualPlanEvent::Completed 返回 UI
```

#### 步骤

1. **在 `execute_command_input` 或 `SendMessage` 处理入口**，添加一条检查点：
   如果 `config.dual_plan.enabled && config.dual_plan.mode != Never`，则调用
   `Router::route(input)` 判断路由

2. **`Router::route()` 接入 router_model seam**：
   - `rule_first = true` 时先用关键字规则
   - 规则未命中 → 调用 `router_model`（通过 LLM Hub 的 complete 接口），解析
     `RouteDecision` JSON
   - router_model 调用失败 → 保守返回 `normal`

3. **路由决策结果处理**：
   - `Route::DualPlan` → 如同当前 `DualPlanRun` 一样异步启动 pipeline
   - 用户输入同时作为 pipeline 任务文本和会话消息
   - 在 pipeline 完成前，用户可继续与 Agent 交互（非阻塞）

4. **配置项**：
   - `mode = "auto"` + `rule_first = true`：先规则，再模型
   - `mode = "auto"` + `rule_first = false`：直接走模型
   - `mode = "always"`：跳过路由，所有输入都进入 pipeline
   - `mode = "never"`：禁用自动路由，仅 `/dual-plan` 可触发

### 4.3 路由注入点选择

| 注入点 | 优点 | 缺点 |
|--------|------|------|
| `execute_command_input` 中 | 输入流统一入口，非侵入 engine | 需要透传 dual_plan_tx，已有改动 |
| `Engine::handle_send_message` | 模式切换自然 | 引擎逻辑更复杂 |
| `Core::handle` (中间层) | 解耦 | 新增抽象层 |

**推荐：`execute_command_input` 或 `handle_user_message` 层** — 最简单，且
已有 dual_plan_tx 通道和 Router 实例可用。

---

## 5. 多模型配置方案

### 5.1 配置格式扩展

当前：
```toml
[dual_plan]
enabled = true
mode = "auto"
primary_model = "deepseek-chat"
secondary_model = "claude-sonnet-4"
judge_model = "deepseek-chat"
finalizer_model = "gpt-4o"
```

V2 扩展（向后兼容，`model` 字段保留简写）：

```toml
[dual_plan]
enabled = true
mode = "auto"

# 简写方式（保持 v1 兼容）
primary_model = "deepseek-chat"

# 详细方式（指定 provider）
[dual_plan.secondary]
provider = "anthropic"
model = "claude-sonnet-4-20250514"
temperature = 0.3
timeout_seconds = 90

[dual_plan.judge]
provider = "deepseek"
model = "deepseek-chat"

[dual_plan.finalizer]
provider = "openai"
model = "gpt-4o"

[dual_plan.router]
provider = "deepseek"
model = "deepseek-chat"
temperature = 0.0
```

### 5.2 StageProviderConfig 数据结构

```rust
/// 单个 stage 的 provider/model 配置
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]  // 兼容简写字符串
pub enum StageModelConfig {
    /// 简写：仅模型名，provider 继承 session 配置
    Short(String),
    /// 完整配置
    Full {
        /// 目标 provider（必须存在于 [providers] 表中）
        provider: Option<String>,
        /// 模型名
        model: String,
        /// 可选覆盖：stage 级 temperature
        #[serde(default)]
        temperature: Option<f32>,
        /// 可选覆盖：stage 级超时
        #[serde(default)]
        timeout_seconds: Option<u64>,
    },
}
```

### 5.3 模型选择器（ModelSelector）

```rust
/// 从配置中为每个 stage 解析出具体的 provider + model
pub struct ModelSelector {
    /// 已解析的 stage 配置（含默认值填充后）
    stages: EnumMap<DualPlanStage, ResolvedStageConfig>,
}

pub struct ResolvedStageConfig {
    pub provider: ApiProvider,
    pub model: String,
    pub temperature: f32,
    pub timeout: Duration,
}
```

`resolve_model` 逻辑增强：
1. 如果 `StageModelConfig::Full { provider: Some(p) }` 且 session 配置中
   有此 provider，则使用该 provider 的 `base_url` + `api_key`
2. 如果 `StageModelConfig::Short(m)`，则使用 session 的当前 provider
3. 如果 `provider` 指定的 provider 在 session 中未配置，则报错（快速失败）

---

## 6. LLM Hub OpenAI-Compatible 接入方式

### 6.1 现状

当前 `DeepSeekClient` 本身就是 OpenAI-compatible（使用 `chat/completions`
endpoint），但 pipeline 未利用现有的 `LlmClient` trait。

### 6.2 V2 方案：基于 LlmClient 的 DualPlanLlm 实现

```rust
/// 基于 LlmClient trait 的 dual-plan LLM 实现
pub struct LlmHubClient {
    /// stage → provider 映射，运行时按需创建子 client
    selectors: HashMap<DualPlanStage, ResolvedStageConfig>,
    /// 共享的 Config（用于按需创建 sub-client）
    config: Arc<Config>,
}

#[async_trait]
impl DualPlanLlm for LlmHubClient {
    async fn complete(
        &self,
        stage: DualPlanStage,
        system: &str,
        user: &str,
    ) -> Result<String> {
        let stage_cfg = self.selectors.get(&stage)
            .ok_or_else(|| anyhow!("no config for stage {stage:?}"))?;

        // 按需创建或复用对应 provider 的客户端
        let client = self.get_or_create_client(stage_cfg.provider)?;

        // 调用非流式 chat completion
        let response = client
            .chat_completion_raw(
                &stage_cfg.model,
                system,
                user,
                stage_cfg.temperature,
                stage_cfg.timeout,
            )
            .await?;

        Ok(response)
    }
}
```

### 6.3 Provider 客户端池

```rust
pub struct ProviderClientPool {
    /// provider → (client, config_hash)
    clients: RwLock<HashMap<ApiProvider, (Arc<dyn LlmClient>, u64)>>,
    config: Arc<Config>,
}

impl ProviderClientPool {
    /// 获取或创建指定 provider 的客户端
    pub async fn get_or_create(&self, provider: ApiProvider) -> Result<Arc<dyn LlmClient>> {
        let config_hash = self.config.provider_config_hash(provider);
        {
            let map = self.clients.read().await;
            if let Some((client, hash)) = map.get(&provider) {
                if *hash == config_hash {
                    return Ok(client.clone());
                }
            }
        }
        // 创建新的客户端
        let client = self.create_client(provider).await?;
        let new_hash = self.config.provider_config_hash(provider);
        let mut map = self.clients.write().await;
        map.insert(provider, (client.clone(), new_hash));
        Ok(client)
    }
}
```

### 6.4 需要 LlmClient 暴露的新接口

当前 `LlmClient` trait 主要面向 streaming + tool calling。需要新增一个简洁的
non-streaming complete 方法：

```rust
#[async_trait]
pub trait LlmClient: Send + Sync {
    // ... 现有方法 ...

    /// Non-streaming chat completion，返回原始文本
    async fn complete_raw(
        &self,
        model: &str,
        system: &str,
        user: &str,
        temperature: f32,
        timeout: Duration,
    ) -> Result<String>;
}
```

---

## 7. 是否需要跨 provider 多 client

### 7.1 结论：需要，但有条件

**需要的理由：**

1. **真实使用场景**：用户可能希望 primary 用 `deepseek-chat`（编码能力强）、
   secondary 用 `claude-sonnet`（架构分析好）、judge 用 `gpt-4o`（评审质量高）
2. **成本优化**：高成本的模型只用于关键 stage（judge / finalizer），候选生成
   可用低成本模型
3. **可靠性**：某个 provider 故障时不影响其他 stage 继续执行（但当前 pipeline
   设计是 all-or-nothing，需要 v2 支持部分降级）

**有条件的理由：**

1. **配置复杂度**：用户需要预先在 `[providers]` 中配置多个 provider 的
   `api_key` / `base_url`
2. **延迟影响**：跨 provider 调用增加整体 pipeline 延迟（DNS 解析、TLS 握手等）
3. **错误处理**：`provider_a` 调用失败时 pipeline 该如何行为？降级、重试、中止？

### 7.2 实施策略

**Phase 1（简化版）**：
- 通过 `provider_config_for()` 从已配置的 provider 列表中读取多 provider
- 每个 pipeline stage 创建独立的临时 `DeepSeekClient` 实例
- 无连接池复用（简单但低效）

**Phase 2（生产版）**：
- 实现 `ProviderClientPool`（连接池 + 配置热加载检测）
- 复用 engine 已有的 `activate_runtime_route` 逻辑
- 支持 provider 级别的 fallback 链

### 7.3 配置示例

```toml
[providers]
[providers.deepseek]
api_key = "${DEEPSEEK_API_KEY}"
base_url = "https://api.deepseek.com"

[providers.anthropic]
api_key = "${ANTHROPIC_API_KEY}"
base_url = "https://api.anthropic.com"

[providers.local]
base_url = "http://localhost:8000/v1"

[dual_plan]
enabled = true
mode = "auto"
primary_model = "deepseek-chat"
secondary = { provider = "anthropic", model = "claude-sonnet-4-20250514" }
judge = { provider = "deepseek", model = "deepseek-chat" }
finalizer = { provider = "local", model = "Qwen2.5-72B-Instruct" }
router = { provider = "deepseek", model = "deepseek-chat", temperature = 0.0 }
```

---

## 8. 风险点

### 8.1 延迟

| 场景 | 估计延迟 | 说明 |
|------|----------|------|
| 单 provider 串行 4 stage | 4 × T | T 为单次 LLM 响应时间 |
| primary + secondary 并行 | 2T + 2T + T | primary/secondary 并行，judge/finalizer 串行 |
| 跨 provider 多 client | +N × 500ms | 每个新 provider 新增 DNS + TLS |

**缓解措施：**
- per-stage timeout（默认 primary/secondary 60s，judge 30s，finalizer 60s）
- `try_join!` 添加单分支超时（`tokio::time::timeout` 包裹每个分支）
- 可选的 stage 级缓存（相同 model + prompt 的调用结果）

### 8.2 Provider API Key 泄露

- pipeline 中需要为不同 provider 传递 api_key
- 日志中需对 api_key 做 sanitize（现有 `redact_url_for_display` 可用）
- 建议：所有 provider 配置读取走现有 secrets 模块

### 8.3 部分 stage 失败

当前：任一 stage 失败 → 整个 pipeline 返回 Err。

V2 可选项：
- **保守**：保持 all-or-nothing，但添加 stage 级重试（1-2 次）
- **激进**：secondary 失败时，用 primary 的方案直接进 judge
- **折中**：judge/finalizer 失败时，直接用 primary 方案（无评审）
- **配置化**：`fallback_strategy = "abort" | "primary_only"` (默认 abort)

### 8.4 配置复杂度

- 多 provider + 多 stage 配置组合爆炸
- **缓解措施**：简写（`primary_model = "model-name"` 复用 session provider）
  始终可用，完整格式只用于需要跨 provider 的场景

### 8.5 调试困难

- 跨 provider 调用链难以追踪
- **缓解措施**：每个 stage 调用添加 tracing span（已有 tracing 基础设施）
- 在 `render_plan()` 中显示每个方案的来源模型名（v1 已有 `model_name` 字段）

---

## 9. 测试计划

### 9.1 单元测试（Rust）

| 测试范围 | 优先级 | 说明 |
|----------|--------|------|
| `StageModelConfig` 解析（短格式） | P0 | `"deepseek-chat"` → Short |
| `StageModelConfig` 解析（完整格式） | P0 | TOML 中的 table 格式 |
| `ModelSelector::resolve` 降级回退 | P0 | 未设置时继承 session model |
| `ModelSelector::resolve` 跨 provider | P0 | provider 存在/不存在 |
| `Router::route` 接入 router_model | P0 | 规则未命中 + 模型返回 normal/dual_plan |
| `Router::route` router_model 调用失败 | P0 | 降级到 normal |
| `ProviderClientPool::get_or_create` | P1 | 创建、复用、配置变更检测 |
| `DualPlanLlm` 在 `LlmHubClient` 上的实现 | P1 | mock LlmClient |

### 9.2 集成测试

| 测试 | 优先级 | 说明 |
|------|--------|------|
| pipeline 用 2 个不同 mock provider 运行 | P0 | primary → provider A, secondary → provider B |
| router_model 返回 DualPlan → 自动触发 pipeline | P1 | 端到端路由 |
| 跨 provider 调用时某 provider 超时 | P1 | stage 级超时隔离 |
| 配置变更后 ProviderClientPool 创建新 client | P2 | 热加载 |

### 9.3 性能/压力测试

| 场景 | 说明 |
|------|------|
| 多 provider 并发 pipeline | 模拟 5 个并发 `/dual-plan` 请求 |
| 单 provider 限流 | 验证 rate limiter 在 pipeline 上下文中生效 |

---

## 10. 分阶段实施步骤

### Phase 1 — Router 自动接入（估时：3-5 天）

**目标**：让 `DualPlanMode::Auto` 能自动将用户输入路由到 dual-plan pipeline

```
改动范围：router.rs, ui.rs (execute_command_input), config.rs
```

1. **Router model seam 接入**（router.rs）
   - 为 `Router` 添加 `DualPlanLlm` 泛型参数（或借 `DualPlanPipeline` 的 LLM）
   - `route()` 在规则未命中时调用 router_model 获取 `RouteDecision`
   - 调用失败时保守返回 `normal`
   
2. **路由注入**（ui.rs `execute_command_input` 或 engine 入口）
   - 普通输入（非 `/` 命令）时调用 `Router::route()`
   - `Route::DualPlan` → 异步启动 DualPlanRun 并通知用户
   - `Route::Normal` → 正常处理

3. **配置项完善**（config.rs）
   - `router_model` 使用 `StageModelConfig` 格式支持 provider 指定
   - `rule_first` 默认 `true`

### Phase 2 — LLM Hub 抽象（估时：5-7 天）

**目标**：用 `ProviderClientPool` + `LlmClient` 替换 `DeepSeekClient` 作为
pipeline 的底层 LLM 实现

```
改动范围：llm_client/mod.rs, client.rs, dual_plan/pipeline.rs, dual_plan/config.rs
```

1. **`LlmClient` trait 新增 `complete_raw` 方法**
   - 非流式调用，返回原始文本
   - `DeepSeekClient` 实现此方法（复用 `dual_plan_complete` 逻辑）

2. **`ProviderClientPool` 实现**
   - 基于 `Config` 创建各个 provider 的客户端
   - 配置哈希检测 → 缓存失效自动重建

3. **`LlmHubClient` 实现 `DualPlanLlm`**
   - 替代当前直接使用 `DeepSeekClient` 的方式
   - 按 stage 选择对应的 provider client

4. **`DualPlanPipeline::new` 接受 `ProviderClientPool`**
   - 原有 `DualPlanLlm` 泛型保留（测试仍可用 `MockLlm`）
   - 新增 `DualPlanPipeline::with_pool()` 便捷构造

### Phase 3 — 跨 Provider 多 Client（估时：3-5 天）

**目标**：真正的跨 provider 多模型调用

```
改动范围：dual_plan/config.rs, dual_plan/pipeline.rs, config.rs
```

1. **`StageModelConfig` 解析逻辑落地**
   - 兼容 `String` 简写和 table 完整格式
   - Provider 存在性验证

2. **pipeline 多 provider 调用**
   - 每个 stage 在 `complete()` 时从 `ProviderClientPool` 获取对应 client
   - primary 和 secondary 可能使用不同 provider 客户端

3. **延迟优化**
   - `try_join!` 添加每个分支的 `tokio::time::timeout`
   - 每个 stage 独立的 timeout 配置

### Phase 4 — 错误处理与降级（估时：2-3 天）

**目标**：Pipeline 的健壮性提升

```
改动范围：dual_plan/pipeline.rs, dual_plan/schemas.rs
```

1. **每 stage 重试**（1-2 次，仅对 transient 错误）
2. **降级策略**
   - `fallback_strategy = "abort"`：任一 stage 失败 → 返回 Err
   - `fallback_strategy = "primary_only"`：secondary/judge 失败时只用 primary 方案
   - `fallback_strategy = "best_effort"`：尽可能收集可用结果
3. **错误消息优化**：每个 stage 的失败信息在 `render_plan()` 中展示

### Phase 5 — 测试与文档（估时：2-3 天）

**目标**：测试覆盖 + 用户文档

```
改动范围：各模块的测试文件, docs/
```

1. 单元测试：`StageModelConfig` 解析、`ModelSelector`、`ProviderClientPool`
2. 集成测试：mock 2-provider pipeline、router_model 端到端
3. 用户文档：dual-plan v2 配置指南、多 provider 设置说明

### 时间线总览

```
Phase 1 (Router 自动接入)      ─── 3-5 天
Phase 2 (LLM Hub 抽象)         ─── 5-7 天  ┐ 可并行
Phase 3 (跨 Provider 多 Client) ─── 3-5 天  ┘
Phase 4 (错误处理与降级)        ─── 2-3 天
Phase 5 (测试与文档)            ─── 2-3 天
                              ─────────
                   合计       约 15-23 天
```

Phase 1 和 Phase 2 有依赖关系（Router 需要 LLM 调用的基础设施），可安排顺
序执行。Phase 2 和 Phase 3 有重叠，可并行推进。Phase 4 和 Phase 5
可在 Phase 2/3 完成后并行执行。

---

## 附录 A：v1 组件清单

| 文件 | 主要类型 | 行数 | 说明 |
|------|----------|------|------|
| `dual_plan/mod.rs` | — | 19 | 模块声明，#![allow(dead_code)] |
| `dual_plan/config.rs` | `DualPlanConfig`, `DualPlanMode`, `DualPlanStage` | 232 | 配置表结构与默认值 |
| `dual_plan/schemas.rs` | `RouteDecision`, `CandidateAnswer`, `JudgeResult`, `FinalExecutionPlan`, `TodoStep`, `ExecutionPolicy` | 453 | 全部结构化 schema |
| `dual_plan/prompts.rs` | `router_prompt`, `primary_prompt`, `secondary_prompt`, `judge_prompt`, `finalizer_prompt` | 285 | 中文 prompt 模板 |
| `dual_plan/router.rs` | `Router` | 333 | 关键字规则路由，router_model seam |
| `dual_plan/pipeline.rs` | `DualPlanPipeline<L>`, `DualPlanLlm`, `MockLlm`, `parse_structured` | 484 | 流水线编排 + 测试 mock |
| `dual_plan/plan_adapter.rs` | `to_update_plan_args` | 329 | FinalExecutionPlan → UpdatePlanArgs |
| `commands/.../dual_plan.rs` | `dual_plan_action` | 118 | `/dual-plan` 命令处理 |
| `tui/ui.rs` (相关部分) | `DualPlanEvent`, `DualPlanRun/Confirm/Cancel` handlers | ~150 | UI 事件循环集成 |
| `client.rs` | `DeepSeekClient::dual_plan_complete` | ~30 | DualPlanLlm 实现 |
| `core/ops.rs` | `Op::InjectDualPlan` | 1 行变体 | 引擎操作定义 |
| `core/engine.rs` | `InjectDualPlan` handler | ~15 | 引擎端处理 |
| `config.rs` | `Config::dual_plan` 字段 | ~5 | 顶层配置字段 |

## 附录 B：术语表

| 术语 | 说明 |
|------|------|
| **Stage** | pipeline 中的一个步骤：primary、secondary、judge、finalizer、router |
| **Provider** | LLM API 提供商（DeepSeek、Anthropic、OpenAI 等），对应 `[providers]` 配置表 |
| **Model** | 具体的模型名（`deepseek-chat`、`claude-sonnet-4`） |
| **LLM Hub** | 多 provider 客户端的管理抽象，为每个 stage 提供正确的 `LlmClient` 实例 |
| **Router** | 决定用户输入走 normal 还是 dual-plan 路径的分类器 |
| **PlanAdapter** | 将 `FinalExecutionPlan` 转换为 `PlanState::update()` 可接受的 `UpdatePlanArgs` |
