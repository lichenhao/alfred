# alfred 深度自审报告 — G-Series Issues 交叉验证

> 审计日期：2026-07-29
> 审计方法：逐条对照 G-01~G-19 issue 描述与当前源码，验证每条 issue 的准确性
> 审计范围：15 crate 源码 + benches/eval 测试 + 编译/测试状态验证
> 编译状态：`cargo build --workspace` ✅ 零 error
> 测试状态：`cargo test --workspace` ✅ 343 passed, 0 failed, 30 ignored

---

## 1. Issue 准确性验证总览

| Issue | 优先级 | 描述准确性 | 实际状态 | 需修复 |
|-------|--------|-----------|---------|--------|
| G-01 | P0 | ✅ 准确 | 7 个 Noop 结构体全部存在于生产代码 | ✅ |
| G-02 | P0 | ✅ 准确 | HeadlessSess/ProdSess/AllowAllPerm/NoopSandbox 全部确认 | ✅ |
| G-03 | P0 | ✅ 准确 | EventEnvelope 已定义但 SSE 未使用；7 个生命周期事件缺失 | ✅ |
| G-04 | P1 | ✅ 准确 | 4 个假实现工具全部确认 | ✅ |
| G-05 | P1 | ✅ 准确 | 无 McpClient/StdioTransport/SseTransport | ✅ |
| G-06 | P1 | ✅ 准确 | decompose_goal 字符串分割；验收短路；BaseAgent.run 用 fs.write | ✅ |
| G-07 | P1 | ❌ **不准确** | ZeroGainTracker + SameToolErrorTracker **已完整实现** | ❌ 已实现 |
| G-08 | P1 | ⚠️ 部分准确 | 并发安全判定**已实现**；大结果落盘/错误级联确实缺失 | ⚠️ 部分 |
| G-09 | P1 | ✅ 准确 | `take().expect()` 一次性消费确认；injection sender 被丢弃确认 | ✅ |
| G-10 | P2 | ✅ 准确 | SkillTool 仅加载 SKILL.md 返回文本，无脚本执行 | ✅ |
| G-11 | P1 | ⚠️ 部分准确 | boundary cache **已实现**；5 级 compact 降级确实缺失 | ⚠️ 部分 |
| G-12 | P2 | ⚠️ 部分准确 | ThinkingLevel 系统**已实现**（7 级+clamp+format）；LlmPrejudge 硬编码确认 | ⚠️ 部分 |
| G-13 | P1 | ✅ 准确 | 仅 Rust grammar；diagnostics 返回 `Ok(Vec::new())` 确认 | ✅ |
| G-14 | P1 | ✅ 准确 | CLI/Server 用 `Capabilities::minimal()` → NoopMemoryEngine | ✅ |
| G-15 | P1 | ✅ 准确 | L177 `get_session("default", ...)` 硬编码确认 | ✅ |
| G-16 | P2 | ✅ 准确 | fallback_model 字段存在但为 None；无 Retry-After/streaming 降级 | ✅ |
| G-17 | P0 | ⚠️ 部分准确 | 已有 18 个黑盒测试，但 interrupt/steer/followup/swarm 覆盖缺失 | ⚠️ 部分 |
| G-18 | P2 | ✅ 准确 | interact() 推送 MessageDelta 而非 UiPending 确认 | ✅ |
| G-19 | P2 | ✅ 准确 | battlefield.rs 无 kg_upsert 调用确认 | ✅ |

### 统计

- **完全准确**：13/19（68%）
- **部分准确**（描述有偏差但核心问题存在）：5/19（26%）
- **完全不准确**（功能已实现）：1/19（5%）

---

## 2. 已实现功能被误报为缺失（Issue 描述偏差）

### 2.1 G-07 完全不准确 — 双熔断器已完整实现

**Issue 声称**：缺少 ZeroGainTracker + SameToolErrorTracker

**实际状态**：
- `crates/alfred-core/src/fuse.rs` — `SameToolErrorTracker`（L16-43）+ `ZeroGainTracker`（L46-78）完整实现
- `crates/alfred-core/src/agent_loop.rs` — 已接入：
  - L83-84：`fuse_same_tool: SameToolErrorTracker::new(opts.max_same_tool_error)`, `fuse_zero_gain: ZeroGainTracker::new(3)`
  - L218：成功时 `self.fuse_zero_gain.reset()`
  - L909-915：unsafe_calls 中检查 zero_gain
  - L930：same_tool_error 检查
  - L959-965：safe_futures 中检查 zero_gain
- `LoopOptions` 有 `max_same_tool_error: u32`（L1315），默认 3（L1338）

**结论**：G-07 应标记为 **已解决** 或删除。

### 2.2 G-08 部分不准确 — 并发安全判定已实现

**Issue 声称**：无 `is_concurrency_safe` 判定，无并行执行

**实际状态**：
- `tool.rs` L33-39：`Tool` trait 有 `is_read_only()` 和 `is_concurrency_safe()` 默认方法
- `agent_loop.rs` L692-965：**已实现完整的并行/串行分流**：
  - L816-820：`safe_futures` + `unsafe_calls` 两个队列
  - L820：`if tool.is_concurrency_safe()` 分流
  - L845：`tokio::spawn` 并行执行 safe tools
  - L869：unsafe_calls 串行执行
  - L950：收集 safe_futures 结果
- 工具 override 状态：
  - Read/Glob/Grep：`is_concurrency_safe: true` ✅
  - Write/Edit/Bash：`is_concurrency_safe: false` ✅
  - WebSearch/WebFetch/AskUser：`is_read_only: true` 但未设 `is_concurrency_safe: true`

**仍然缺失的部分**：
- 大结果落盘（400KB 阈值 + 200KB 预览）— 确实未实现
- 错误级联策略（只级联 Bash 错误）— 确实未实现
- Bash 的 `is_read_only` 动态判定（解析命令是否含写操作）— Bash 固定 `false`

**结论**：G-08 应缩减为"大结果落盘 + 错误级联策略 + Bash 动态只读判定"，并发安全判定部分已解决。

### 2.3 G-11 部分不准确 — Boundary cache 已实现

**Issue 声称**：无 boundary cache，无 `cache_control` 标记

**实际状态**：
- `prompt.rs` L67：`---boundary:{name}:{cache_scope}---` 哨兵已实现
- `prompt.rs` L77-83：session_cache 缓存非动态 section
- `prompt.rs` L95：渲染后写入 `---boundary:{name}:{cache_scope}---\n{rendered}`
- `agent_loop.rs` L454：`cache_control: vec![]` 字段存在
- `CacheScope` 枚举有 `Global`/`Session`/`None` 三个值
- `SimpleCompactor` 保留 task_anchors（`preserves_task_anchors: true`）

**仍然缺失的部分**：
- 5 级 compact 降级（L1~L5）— 确实只有 SimpleCompactor（projection-style）
- LLM 摘要 compact — 确实未实现
- NO_TOOLS_PREAMBLE — 确实未实现
- model_switch_compact — 确实未实现
- compact 收益检查（<5% 升级）— 确实未实现

**结论**：G-11 应缩减为"5 级 compact 降级策略"，boundary cache 部分已解决。

### 2.4 G-12 部分不准确 — ThinkingLevel 系统已实现

**Issue 声称**：无 7 级 thinking level + 10 种 format 映射

**实际状态**：
- `model.rs` L209-285：`ThinkingLevel` 枚举（7 级：Off/Minimal/Low/Medium/High/XHigh/Max）
- `model.rs` L216-246：`clamp_thinking_level` 向上优先回退算法
- `model.rs` L251-285：`thinking_format` 映射（含 thinking_budget 按级别分配）
- `ThinkingLevelMap` 有 off/minimal/low/medium/high/xhigh/max 七个字段
- `ThinkingSpec` 包含 level_map + format

**仍然缺失的部分**：
- LlmPrejudge 硬编码 `Complexity::Moderate`（L197-199）— 确认未修复
- 10 种 thinking format（实际只有 reasoning_effort + thinking_budget 两种）— 覆盖面不足
- model_switch_compact — 确实未实现

**结论**：G-12 应缩减为"LlmPrejudge 接 LLM + 扩展 thinking format 覆盖面"，ThinkingLevel 核心系统已解决。

### 2.5 G-17 部分不准确 — 黑盒测试已有基础覆盖

**Issue 声称**：7 个必须项全部缺失

**实际状态**（18 个黑盒测试已存在）：
- `blackbox_eval.rs`：12 个测试（file_create/read/edit, code_understanding, search, bash, git, multi_turn_context, error_recovery, security, independent_task, bug_fix, feature_addition, memory_store）
- `e2e_llm_forensics.rs`：3 个测试（headless tool call, server SSE, multi_session concurrent）
- `server_eval.rs`：3 个测试（HTTP endpoints, multi_tenant_isolation, SSE event format）

**已有覆盖**：
- ✅ 多轮对话时序：`eval_multi_turn_context`
- ✅ SSE 事件格式：`server_sse_event_format` + `e2e_server_http_sse_forensics`
- ✅ 工具调用覆盖：12 个 blackbox_eval 覆盖多种工具
- ✅ 多 session 并发：`server_multi_tenant_isolation` + `e2e_multi_session_concurrent_forensics`
- ✅ Token usage：`e2e_server_http_sse_forensics` 检查 Usage 事件

**仍然缺失的覆盖**：
- ❌ interrupt/steer/followup 注入事件流验证
- ❌ Swarm goal 执行事件流
- ❌ EventEnvelope 格式验证（因 G-03 未修复，当前无法验证）
- ⚠️ 工具调用覆盖率不完整（未覆盖 Agent/Skill/WebSearch/WebFetch/AskUser/PlanGate）

**结论**：G-17 应缩减为"interrupt/steer/followup + swarm goal + 工具覆盖率"3 个缺失项，其余已有基础覆盖。

---

## 3. 确认的严重违规清单（按优先级排序）

### P0 — 违反铁律，基础功能受损

#### 3.1 G-01: 7 个 Noop 结构体在生产代码中

**证据**（全部验证通过）：
```
capability.rs:131  NoopCompactor        — should_compact→false, compact→Ok(Usage::zero())
error.rs:15        NoopUsageSink        — report(){} 丢弃所有 usage
mcp.rs:80          NoopMcpRegistry      — list_servers→vec![], call_tool→Err
memory.rs:76       NoopMemoryEngine     — 11 方法全返回空
perception.rs:168  NoopPerceptionEngine — 9 方法全返回空 / LspUnavailable
trace.rs:83        NoopEventSink        — 4 方法空体
verification.rs:41 NoopVerificationEngine— verify→Ok(0.0), accept→Ok(false)
```

`Capabilities::minimal()` 用 6 个 Noop 填充核心能力。

**影响**：记忆/感知/验证/MCP/事件/Usage/Compaction 七大能力静默失效。

#### 3.2 G-02: CLI/Server 会话空壳

**证据**（全部验证通过）：
- `headless.rs:342` — `append_message → Ok(0)` 消息丢弃
- `headless.rs:343` — `active_messages → Ok(vec![])` 历史为空
- `headless.rs:350-358` — `AllowAllPerm` 永远 Allow
- `headless.rs:360-367` — `NoopSandbox` 所有验证 Ok(())
- `engine.rs:255-257` — ProdSess 同样空壳
- `alfred-infra` 有 `SqliteSessionStore`、`alfred-permission` 有 `DefaultPermissionEngine`、`alfred-sandbox` 有 `DefaultSandboxEngine` — 真实实现已存在但未接入

**影响**：多轮对话不可能工作；安全防线全部失效。

#### 3.3 G-03: SSE 事件流不符合规范

**证据**（全部验证通过）：
- `event.rs:51` — `EventEnvelope` 结构体已定义但
- `router.rs:160` — SSE 仍直接序列化 `AgentEvent`，不包装 `EventEnvelope`
- `router.rs:160,186` — event name 硬编码 `"event"`，不使用 `type_name()`
- AgentEvent 缺少 7 个生命周期变体：`LoopStarted`/`LoopEnded`/`TurnStart`/`TurnEnd`/`UserMessageReceived`/`ToolCallStart`/`ToolCallEnd`

**影响**：黑盒测试无法验证事件生命周期；SSE 客户端无法关联事件链。

### P1 — 功能缺失/假实现

#### 3.4 G-04: 4 个假实现工具

**证据**（全部验证通过）：
- `meta.rs:63` — PlanGateTool: `"plan mode entered"`
- `meta.rs:310` — WebSearchTool: `"web search queued for: {query}"`
- `meta.rs:378` — WebFetchTool: `"web fetch queued: {url}"`
- `meta.rs:453` — AskUserTool: `"question sent to user: {question}"`

返回 `Ok` 伪装成功，LLM 和用户被欺骗。

#### 3.5 G-09: Injection 通道一次性消费

**证据**（验证通过）：
- `session_mgr.rs:62-76` — `take().expect("build_injection called twice")`
- `headless.rs:124` — `let _ = session.injection().steer` sender 丢弃
- `engine.rs:276` — `let _ = caps_template.session.injection().steer` sender 丢弃

**影响**：`continue_session` 在 `send_message` 后调用会 panic。

#### 3.6 G-06: Swarm 协同混战

**证据**（全部验证通过）：
- `commander.rs:302` — `decompose_goal` 用 `split(';'|'\n'|'。')` 不调 LLM
- `commander.rs:135` — 验收短路 `|| task_results.iter().all(|r| r.success)`
- `agent.rs:213` — `BaseAgent.run` 用 `caps.fs.write` 占位不调 LLM
- `battlefield.rs` — 无 TaskDag/depends_on/拓扑排序
- `battlefield.rs:113-130` — 资源锁无等待队列/死锁检测

#### 3.7 G-14: Memory/KG 未接入 AgentLoop

**证据**（验证通过）：
- `headless.rs:374` — `Capabilities::minimal()` → `NoopMemoryEngine`
- `alfred-memory` 有完整的 InMemory + SQLite 实现（KG/DAG/recall/store）但未接入

#### 3.8 G-15: 多租户隔离不完整

**证据**（验证通过）：
- `router.rs:177` — `get_session("default", &session_id)` 硬编码
- `router.rs:44-50` — header 缺失时 fallback 到 `"default"`
- 无 `max_sessions_per_tenant` 限制

#### 3.9 G-13: 感知系统仅 Rust + diagnostics 空

**证据**（验证通过）：
- `engine.rs:236` — `diagnostics() → Ok(Vec::new())`
- `ast.rs:23` — 仅 `tree_sitter_rust::LANGUAGE`
- 无 LSP 客户端实现

### P2 — 功能不完整

#### 3.10 G-10: Skill 无执行引擎

`exec.rs:554-557` — SkillTool 仅返回 SKILL.md 文件内容，无脚本执行。

#### 3.11 G-16: 错误恢复不完整

`agent_loop.rs:1306` — `fallback_model: Option<String>` 字段存在但永远 `None`。无 Retry-After 解析，无 streaming 降级。

#### 3.12 G-18: UI 交互事件类型错误

`ui_sink.rs:106` — `interact()` 推送 `AgentEvent::MessageDelta` 而非 `UiPending`。

#### 3.13 G-19: Agent 协同关系无 KG 建模

`battlefield.rs` — 无 `kg_upsert` 调用，无 agent 协同关系实体。

#### 3.14 G-05: MCP 无客户端实现

全项目无 `McpClient`/`StdioTransport`/`SseTransport`。

---

## 4. 需要修正的 Issue 描述

### 4.1 G-07 应标记为"已解决"

G-07 描述的 ZeroGainTracker + SameToolErrorTracker 双熔断器已完整实现并在 agent_loop.rs 中接入。建议：
- 将 G-07 标记为 `已解决`
- 或删除 G-07

### 4.2 G-08 应缩减范围

G-08 的核心问题（并发安全判定 + 并行执行）已解决。剩余：
- 大结果落盘（400KB 阈值）
- 错误级联策略（Bash 错误级联，Read 错误不级联）
- Bash `is_read_only` 动态判定

建议将 G-08 降级为 P2，标题改为"工具系统缺少大结果落盘 + 错误级联策略"。

### 4.3 G-11 应缩减范围

G-11 的 boundary cache 部分已解决。剩余：
- 5 级 compact 降级（L1~L5）
- LLM 摘要 compact
- compact 收益检查
- model_switch_compact

建议将 G-11 标题改为"缺少 5 级 compact 降级策略"。

### 4.4 G-12 应缩减范围

G-12 的 ThinkingLevel 系统已解决。剩余：
- LlmPrejudge 硬编码 `Complexity::Moderate`
- thinking format 覆盖面不足（仅 2 种，应扩展到 10 种）
- model_switch_compact

建议将 G-12 标题改为"LlmPrejudge 硬编码 + thinking format 覆盖不足"。

### 4.5 G-17 应缩减范围

G-17 声称"7 个必须项全部缺失"不准确。已有 18 个黑盒测试覆盖 5/7 项。剩余：
- interrupt/steer/followup 注入测试
- Swarm goal 事件流测试
- EventEnvelope 格式验证（依赖 G-03 修复）

建议将 G-17 标题改为"黑盒测试缺少 injection + swarm goal 覆盖"。

---

## 5. 修复优先级建议（修正后）

### 第一优先（P0 — 铁律违规 + 基础功能受损）

| # | Issue | 工作量 | 依赖 |
|---|-------|--------|------|
| 1 | G-01 删除 7 Noop → builder 模式 | 2h | 无 |
| 2 | G-02 CLI/Server 接入真实实现 | 2h | G-01 |
| 3 | G-03 EventEnvelope SSE + 7 生命周期事件 | 3h | 无 |

### 第二优先（P1 — 功能缺失/假实现）

| # | Issue | 工作量 | 依赖 |
|---|-------|--------|------|
| 4 | G-04 4 个假工具 → 真实实现或 Err | 2h | 无 |
| 5 | G-09 injection 通道可重复使用 | 1.5h | 无 |
| 6 | G-14 Memory/KG 接入 AgentLoop | 1.5h | G-01 |
| 7 | G-06 Swarm decompose_goal 接 LLM + 修复验收 | 3h | G-14 |
| 8 | G-15 多租户隔离修复 | 1h | 无 |
| 9 | G-13 diagnostics 返回 Err 或真实实现 | 0.5h | 无 |

### 第三优先（P1/P2 — 补全已实现功能的缺失部分）

| # | Issue | 工作量 | 依赖 |
|---|-------|--------|------|
| 10 | G-08 大结果落盘 + 错误级联 | 2h | 无 |
| 11 | G-11 5 级 compact 降级 | 3h | 无 |
| 12 | G-12 LlmPrejudge 接 LLM + format 扩展 | 2h | 无 |
| 13 | G-17 补充 injection + swarm 黑盒测试 | 2h | G-03 + G-09 |

### 第四优先（P2 — 长期能力建设）

| # | Issue | 工作量 | 依赖 |
|---|-------|--------|------|
| 14 | G-05 MCP 客户端实现 | 4h | 无 |
| 15 | G-10 Skill 执行引擎 | 3h | 无 |
| 16 | G-16 Fallback model + streaming 降级 | 2h | 无 |
| 17 | G-18 UI 事件类型 + Permission dialog | 2h | 无 |
| 18 | G-19 Agent 协同 KG 建模 | 3h | G-06 + G-14 |

### 总工时估算

- P0：~7h
- P1：~10h
- P1/P2 补全：~9h
- P2 长期：~14h
- **总计：~40h**（并行后墙钟时间 ~25h）

---

## 6. 依赖关系图（修正后）

```
G-01 (Noop 删除) ─────┬── 阻塞 G-02（CLI/Server 接入需 builder 模式）
                      └── 阻塞 G-14（memory 接入需删除 NoopMemoryEngine）

G-02 (CLI/Server) ──── 部分阻塞 G-17（黑盒测试依赖真实 session）

G-03 (事件规范) ────── 阻塞 G-17（EventEnvelope 格式验证）

G-09 (Injection) ───── 部分阻塞 G-17（injection 测试依赖可重复通道）

G-14 (Memory 接入) ──── 阻塞 G-06（swarm DAG 需 memory）
                    └── 阻塞 G-19（协同 KG 需 memory）

G-06 (Swarm) ───────── 阻塞 G-19（协同 KG 需 swarm dispatch）

独立可并行：G-04, G-05, G-08, G-10, G-11, G-12, G-13, G-15, G-16, G-18
```

---

## 7. 建议的并行执行策略

### 组 A（P0 基础 — 3 agent 并行）
- Agent 1: G-01 删除 Noop → builder 模式
- Agent 2: G-03 EventEnvelope + 生命周期事件
- Agent 3: G-04 4 个假工具修复

### 组 B（P1 功能 — 等 G-01 完成）
- Agent 4: G-02 CLI/Server 接入真实实现（依赖 G-01）
- Agent 5: G-14 Memory/KG 接入（依赖 G-01）
- Agent 6: G-09 injection 通道修复（独立）

### 组 C（P1/P2 补全 — 独立并行）
- Agent 7: G-15 多租户隔离
- Agent 8: G-13 diagnostics 修复
- Agent 9: G-08 大结果落盘 + 错误级联

### 组 D（P1 Swarm — 等 G-14 完成）
- Agent 10: G-06 Swarm decompose_goal + 验收修复

### 组 E（黑盒测试 — 等 G-03 + G-09）
- Agent 11: G-17 补充 injection + swarm 测试

### 组 F（P2 长期 — 独立并行）
- Agent 12: G-05 MCP 客户端
- Agent 13: G-10 Skill 执行引擎
- Agent 14: G-11 5 级 compact
- Agent 15: G-12 LlmPrejudge + format 扩展

---

## 8. 结论

G-Series issues 整体质量较高，13/19 完全准确。但有 5 个 issue 部分不准确（描述了已实现的功能为缺失），1 个完全不准确（G-07）。

**关键发现**：
1. **G-07 应删除** — 双熔断器已完整实现
2. **G-08/G-11/G-12/G-17 应缩减范围** — 核心功能已实现，仅剩余扩展部分
3. **P0 修复应优先 G-01 → G-02 → G-03** — 这是铁律违规和基础功能问题
4. **真实实现已存在但未接入**是最大浪费 — `alfred-infra/permission/sandbox/memory` 的真实实现被 Noop 替代
5. **编译和测试全部通过** — 当前 343 tests passed, 0 failed，但通过是因为 Noop 返回空值不报错