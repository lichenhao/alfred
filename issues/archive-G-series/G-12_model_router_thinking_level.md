# G-12: 模型路由器 LlmPrejudge 硬编码 + 缺少 thinking level 映射

> 优先级：P2（模型能力不完整）
> 创建日期：2026-07-29
> 关联：P-05（ModelRouter TODO）；参考 pi §1/§3；metacodes §3

## 问题

模型路由器有两个严重缺陷：

1. **LlmPrejudge 硬编码 `Complexity::Moderate`**：`model.rs:198` 中复杂度判定永远返回 Moderate，不调用 LLM
2. **无 thinking level 映射**：缺少 pi 的 7 级 thinking level + 10 种 format 映射，无法按模型调整 reasoning 强度

## 证据

### LlmPrejudge 硬编码

`crates/alfred-core/src/model.rs:198`:
```rust
// LlmPrejudge 硬编码 Complexity::Moderate
// 不调用 LLM 进行复杂度判定
```

### 无 thinking level

`crates/alfred-core/src/model.rs` — 无 `ThinkingLevel`/`ThinkingSpec`/`ThinkingFormat` 定义：
- 无 7 级 thinking level（off/minimal/low/medium/high/xhigh/max）
- 无 per-model thinking level map
- 无 10 种 thinking format（reasoning_effort/openrouter/deepseek/together/zai/qwen/...）
- 无 `clampThinkingLevel` 算法

## 与参考产品对照

### pi 的 thinking level 系统

`packages/coding-agent/src/core/model-config.ts:82-95`：

**7 级 thinking**：`off, minimal, low, medium, high, xhigh, max`

**10 种 thinkingFormat**：
| Format | Provider | 机制 |
|--------|----------|------|
| `reasoning_effort` | Anthropic | 直接传 "low"/"medium"/"high" |
| `openrouter` | OpenRouter | reasoning object |
| `deepseek` | DeepSeek | thinking_budget |
| `together` | Together | reasoning_effort |
| `zai` | ZAI | thinking object |
| `qwen` | Qwen | enable_thinking + thinking_budget |
| `qwen-chat-template` | Qwen | chat template 注入 |
| `chat-template` | 通用 | chat template |
| `string-thinking` | 通用 | 字符串思考注入 |
| `ant-ling` | AntLing | — |

**clampThinkingLevel 算法** (`models.ts:674-693`)：
- 向上优先回退：如果 model 不支持 `high`，回退到 `medium` 而非 `off`
- 三态 map 值：`string`（provider 值）/ `null`（不支持）/ `undefined`（缺失用默认）

### metacodes 的 model_switch_compact

`agent_loop.zig` — compact 后切换模型：
- 旧模型执行 compact（生成摘要）
- 仅大→小触发（大模型 compact 后切小模型节省成本）
- compact 前后模型切换有完整状态管理

## 影响

- **复杂度判定失效**：所有任务被标记为 Moderate，模型路由无法基于复杂度选择
- **无法调整 reasoning 强度**：所有请求使用默认 thinking level，简单任务浪费 token，复杂任务 reasoning 不足
- **多 provider 支持不完整**：无法支持 DeepSeek/Qwen/OpenRouter 等 provider 的 thinking 参数

## 修复方案

1. **LlmPrejudge 接入 LLM**：
   - 调用小模型（如 Haiku）判定任务复杂度
   - 返回 `Simple`/`Moderate`/`Complex`/`Research`
   - 基于复杂度路由到不同模型
2. **新增 ThinkingLevel 系统**：
   - 7 级：`Off`/`Minimal`/`Low`/`Medium`/`High`/`XHigh`/`Max`
   - `ThinkingLevelMap`：per-model 映射，三态（支持/不支持/默认）
   - `ThinkingFormat`：10 种 format 枚举
   - `clamp_thinking_level`：向上优先回退算法
3. **ModelConfig 扩展**：
   - 每个 model 配置 `thinking_level_map` + `thinking_format`
   - AgentLoop 根据 task complexity 选择 thinking level
4. **model_switch_compact**：
   - compact 后切换到更小模型
   - 仅大→小触发

## 验收

- LlmPrejudge 调用小模型判定复杂度，返回不同 Complexity 值
- `ThinkingLevel::High` 在 Claude Sonnet 上映射为 `reasoning_effort: "high"`
- `ThinkingLevel::High` 在 GPT-4o 上映射为 `null`（不支持，回退到 `Medium`）
- DeepSeek R1 的 `ThinkingLevel::Medium` 映射为 `thinking_budget: 16384`
- 白盒测试覆盖 clamp 算法的向上回退逻辑