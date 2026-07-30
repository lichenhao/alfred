# 交叉分析报告：Mock 实现污染 + 事件不完整 + 黑盒覆盖不足

> 2026-07-29 深度调研产出

---

## 一、伪实现绕过功能逻辑

### 1.1 core crate 中的 7 个空实现（生产代码）

| 空实现 | 文件:行 | 用途 | 实际行为 | 应有行为 | 严重性 |
|---|---|---|---|---|---|
| `NoopMemoryEngine` | `core/memory.rs:76` | `Capabilities::minimal()` 默认 | 所有方法返回空/nil | 应调用 `alfred-memory` 的真实实现 | **严重** |
| `NoopPerceptionEngine` | `core/perception.rs:168` | `Capabilities::minimal()` 默认 | 所有方法返回空 | 应调用 `alfred-perception` 的真实实现 | **严重** |
| `NoopVerificationEngine` | `core/verification.rs:41` | `Capabilities::minimal()` 默认 | 返回 `Inconclusive` | 应调用 `alfred-verification` 的真实实现 | **严重** |
| `NoopMcpRegistry` | `core/mcp.rs:80` | `Capabilities::minimal()` 默认 | 返回空/错误 | 应有真实 MCP 客户端 | **中等** |
| `NoopCompactor` | `core/capability.rs:131` | `Capabilities::minimal()` 默认 | `should_compact` 永远返回 false | 应使用 `SimpleCompactor` | **严重** |
| `NoopEventSink` | `core/trace.rs:83` | `Capabilities::minimal()` 默认 | 丢弃所有事件 | 应使用 `SqliteEventLog` | **严重** |
| `NoopUsageSink` | `core/error.rs:15` | `ProviderCtx` 构造 | 丢弃 token 用量 | 应累积用量 | **中等** |

**核心问题不是命名，而是逻辑被静默跳过**：`Capabilities::minimal()` 是生产代码中唯一的能力构建入口，它把 7 个核心能力全部填了空实现。调用方执行到这些路径时不会报错，功能被静默绕过。正确做法是用 `todo!()` 或 `Err(NotImplemented)` 让执行到此处时立即报错。

- **记忆系统不工作**（NoopMemoryEngine——静默返回空）
- **感知系统不工作**（NoopPerceptionEngine——静默返回空）
- **完成判定不工作**（NoopVerificationEngine——静默返回 Inconclusive）
- **上下文压缩不工作**（NoopCompactor——静默返回 false）
- **事件不落盘**（NoopEventSink——静默丢弃）
- **MCP 不工作**（NoopMcpRegistry——静默返回空）

### 1.2 CLI headless 模式中的 5 个 Mock 实现

| Mock 实现 | 文件:行 | 实际行为 | 严重性 |
|---|---|---|---|
| `HeadlessSess` | `cli/headless.rs:335` | `append_message` 返回 `Ok(0)`，`active_messages` 返回 `Ok(vec![])` | **致命** — 会话历史完全丢失，多轮对话不可能 |
| `AllowAllPerm` | `cli/headless.rs:350` | 所有权限请求返回 `Allow` | **严重** — 无安全边界 |
| `NoopSandbox` | `cli/headless.rs:360` | 所有验证返回 `Ok(())` | **严重** — 无沙箱保护 |
| `EmptyConfig` | `cli/headless.rs:369` | 所有配置查询返回 `None` | **低** |
| `LocalFs`/`LocalShell`/`LocalExecEnv` | `cli/headless.rs:257-333` | 真实实现 | ✅ 合格 |

### 1.3 server engine.rs 中的 Mock 实现

| Mock 实现 | 文件:行 | 实际行为 | 严重性 |
|---|---|---|---|
| `ProdSess` | `server/engine.rs:248` | 同 `HeadlessSess`，`append_message`/`active_messages` 返回空 | **致命** |
| `AllowAllPerm` | `server/engine.rs:230` | 同上 | **严重** |
| `NoopSandbox` | `server/engine.rs:239` | 同上 | **严重** |
| `new_mock()` 中的全部 Mock | `server/engine.rs:301-425` | `MockFs`/`MockShell`/`MockExecEnv`/`MockSess`/`MockPerm`/`MockSandbox`/`MockConfig` | **仅在 `AppState::new_mock()` 中使用** |

### 1.4 硬编码/占位实现

| 位置 | 文件:行 | 实际行为 | 严重性 |
|---|---|---|---|
| `LlmPrejudge.assess_complexity()` | `core/model.rs:198` | 硬编码返回 `Complexity::Moderate` | **中等** |
| `SimpleCompactor.compact()` | `core/compactor.rs:84` | 只移动 boundary 指针，不调用 LLM 生成摘要 | **中等** |
| `BaseAgent.run()` | `swarm/agent.rs:168` | 用 `caps.fs.write()` 写文件占位，不调用 LLM | **严重** |
| `perception.diagnostics()` | `perception/engine.rs` | 返回空 Vec | **低** |
| `AgentTool::new()` | `tools/agent.rs` | 降级为文本"delegation queued" | **严重** |

### 1.5 `unimplemented!()` 调用

| 位置 | 文件:行 | 上下文 | 严重性 |
|---|---|---|---|
| `MockSess.injection()` | `server/engine.rs:403` | `new_mock()` 中 | 低（mock 专用） |
| `MockSandbox.platform_profile()` | `server/engine.rs:420` | `new_mock()` 中 | 低 |
| `MockSess.injection()` | `swarm/commander.rs:520` | swarm test | 低 |
| `MockSandbox.platform_profile()` | `swarm/commander.rs:537` | swarm test | 低 |

---

## 二、SSE 事件不完整

### 2.1 缺失的事件变体

`AgentEvent` enum 有 20 个变体，但**缺少关键的生命周期事件**：

| 缺失事件 | 应有含义 | 影响 |
|---|---|---|
| `LoopStarted` | AgentLoop 启动 | 只写入 trace，不作为 AgentEvent 发出 |
| `LoopEnded` | AgentLoop 结束 | 不存在 |
| `TurnStart` | 一轮 LLM call 开始 | 不存在，无法区分 turn 边界 |
| `TurnEnd` | 一轮 LLM call 结束 | 不存在 |
| `UserMessageReceived` | 收到用户消息 | 不存在，SSE 流中看不到用户输入 |
| `ToolCallStart` | 工具开始执行 | 不存在，`ToolCall` 在权限检查前就发了 |
| `ToolCallEnd` | 工具执行完成 | 不存在，`ToolResult` 是结果但不标记结束 |
| `ContextCompacted` | 上下文压缩 | 存在但 NoopCompactor 永远不触发 |

### 2.2 事件信封元数据丢失

`EventEnvelope` 结构有 5 个元数据字段：

```rust
pub struct EventEnvelope {
    pub id: u64,           // 单调递增事件 id
    pub turn_index: u32,  // turn 序号
    pub trace_id: String,  // run 级 trace id
    pub timestamp: DateTime<Utc>,  // UTC 时间戳
    pub r#type: String,    // 事件类型名
    pub payload: AgentEvent,
}
```

但 `emit()` 函数（`agent_loop.rs:1156`）只发送 `envelope.payload`（裸 AgentEvent），**丢弃了 id/turn_index/trace_id/timestamp/type**。

SSE 消费者收到的 JSON：
```json
{"MessageDelta":{"text":"Hello"}}
```

应该收到的 JSON：
```json
{
  "id": 3,
  "turn_index": 1,
  "trace_id": "dea7fcd3-...",
  "timestamp": "2026-07-28T22:17:43.281Z",
  "type": "MessageDelta",
  "payload": {"MessageDelta":{"text":"Hello"}}
}
```

**根因**：`AgentStream` 类型定义为 `Stream<Item = Result<AgentEvent, ErrorKind>>`，不是 `Stream<Item = Result<EventEnvelope, ErrorKind>>`。

### 2.3 实际 SSE 事件时序分析

从 `e2e_server_http_sse_forensics` 测试捕获的实际 SSE 流：

```
event: event
data: {"MessageStart":{"role":"Assistant"}}

event: event
data: {"MessageDelta":{"text":"Hello"}}

event: event
data: {"Usage":{"cache_read_tokens":0,"cache_write_tokens":0,"cost_usd":0.0,"input_tokens":924,"output_tokens":18}}

event: event
data: "MessageStop"

event: event
data: {"Done":{"evidence":null}}
```

**问题**：
1. 所有事件的 `event:` 字段都是 `"event"`——没有区分类型（应该是 `event: MessageStart` / `event: MessageDelta` 等）
2. 没有 trace_id、timestamp、turn_index
3. 没有用户消息事件
4. 没有 TurnStart/TurnEnd
5. `MessageStop` 被序列化为裸字符串 `"MessageStop"`，不是 JSON 对象
6. `event:` 字段在 router.rs 中硬编码为 `"event"`（`sse_event("event", ...)`）

### 2.4 SSE 事件格式问题

`router.rs:487` 的 `sse_event` 函数：
```rust
fn sse_event(event: &str, data: &serde_json::Value) -> axum::response::sse::Event {
    Event::default().event(event).data(data.to_string())
}
```

所有事件都用 `sse_event("event", ...)` ——event name 永远是 `"event"`。
应该用 `sse_event(event.type_name(), ...)` 区分事件类型。

---

## 三、黑盒测试覆盖度分析

### 3.1 当前黑盒测试清单

| 测试文件 | 测试数 | 模式 | 覆盖 |
|---|---|---|---|
| `blackbox_eval.rs` | 12 | headless CLI | 文件操作/搜索/Bash/多轮/错误恢复/安全 |
| `e2e_llm_forensics.rs` | 3 | headless + server | 工具调用/SSE 格式/多 session |
| `server_eval.rs` | 3 | server HTTP | API 端点/租户隔离/SSE 格式 |
| **总计** | 18 | | |

### 3.2 缺失的黑盒覆盖

| 维度 | 缺失场景 | 严重性 |
|---|---|---|
| **多轮对话时序** | 没有测试验证 Turn 1 → Tool → Turn 2 → Tool → Turn 3 的完整事件序列 | **致命** |
| **事件生命周期** | 没有验证每个 turn 的事件顺序：TurnStart → UserMessage → LLMCall → MessageDelta → ToolCall → ToolResult → TurnEnd | **致命** |
| **trace_id 贯穿** | 没有 trace_id，无法关联同一 run 的事件 | **严重** |
| **timestamp** | 没有时间戳，无法计算 inter-turn gap | **严重** |
| **工具调用覆盖率** | 没有统计哪些工具被调用、哪些没被调用 | **中等** |
| **Token 累计** | 没有验证多 turn 的 token 累加 | **中等** |
| **Cache 命中** | 没有验证 prompt cache 命中率 | **中等** |
| **中断/继续** | 没有测试 interrupt → continue 的事件流 | **严重** |
| **Steer** | 没有测试 inter-turn steer 的事件流 | **严重** |
| **FollowUp** | 没有测试 post-run followup 的事件流 | **严重** |
| **Swarm goal** | `server_eval.rs` 只验证 API 响应，不验证 goal 执行事件 | **严重** |
| **SSE 多消费者** | 没有测试多个 SSE 客户端订阅同一 session | **中等** |
| **会话恢复** | 没有测试 session 恢复后的事件连续性 | **严重** |
| **错误事件** | 没有验证 LLM 错误时的事件格式 | **中等** |
| **Compact 事件** | 没有验证 ContextCompacted 事件（因为 NoopCompactor 不触发） | **中等** |

### 3.3 黑盒测试中的白盒残留

之前的 `server_eval.rs` 和 `e2e_llm_forensics.rs` 引用了 `alfred-server`/`alfred-proto`/`alfred-core` 等 crate —— 已在本轮修复为纯黑盒（只依赖 `serde`/`tokio`/`reqwest`/`tempfile`/`toml`）。

`benches/eval/Cargo.toml` 现在不依赖任何 `alfred-*` crate。✅

---

## 四、两种交付模式的差距

### 4.1 CLI 模式（headless 单 session）

**现状**：
- ✅ 能启动、调 LLM、调工具、输出到 stdout
- ❌ 会话历史丢失（`HeadlessSess.append_message` 返回 `Ok(0)`）
- ❌ 多轮对话不工作（`active_messages` 返回空）
- ❌ 无记忆/感知/判定/压缩/MCP
- ❌ 无沙箱/权限
- ❌ 事件不落盘（NoopEventSink，已部分修复但 headless 未注入）
- ❌ stdout 只打印 MessageDelta，丢失其他事件

### 4.2 Server 模式（HTTP 多 session）

**现状**：
- ✅ HTTP API 9 个端点可用
- ✅ 多租户 session 隔离
- ✅ SSE 事件流格式正确（event: + data: JSON）
- ✅ 真实 LLM 调用成功
- ❌ 会话历史丢失（`ProdSess.append_message` 返回 `Ok(0)`）
- ❌ 多轮对话不工作
- ❌ SSE 事件不完整（缺 TurnStart/UserMessage 等）
- ❌ SSE 事件无 trace_id/timestamp
- ❌ event name 都是 "event" 不区分类型
- ❌ 无记忆/感知/判定/压缩/MCP
- ❌ 无沙箱/权限
- ❌ Swarm goal 只用 BaseAgent 占位

---

## 五、修复优先级

### P0（致命 — 基本功能不可用）

1. **`SessionHandle` 实现真实会话存储** — `HeadlessSess`/`ProdSess` 的 `append_message`/`active_messages` 必须真正存储消息，否则多轮对话不可能
2. **`AgentStream` 改为返回 `EventEnvelope`** — SSE 必须包含 trace_id/timestamp/turn_index/id
3. **SSE event name 区分类型** — 用 `event.type_name()` 而非硬编码 `"event"`

### P1（严重 — 功能不完整）

4. **`Capabilities::minimal()` 不应用 Noop 填充** — 应改为 `Capabilities::full()` 或 builder 模式，强制调用方注入真实实现
5. **添加缺失事件变体** — `TurnStart`/`TurnEnd`/`UserMessageReceived`/`LoopStarted`/`LoopEnded`
6. **CLI headless 注入真实 caps** — memory/perception/verification/compactor/event_sink
7. **Server `new_production` 注入真实 caps** — 同上
8. **`SimpleCompactor` 替换 `NoopCompactor`** — 至少用投影式 compact
9. **`BaseAgent.run()` 调用 LLM** — 不用 fs.write 占位

### P2（中等 — 评测覆盖）

10. **黑盒多轮对话时序测试** — 验证完整事件生命周期
11. **黑盒 interrupt/steer/followup 测试** — 验证注入事件流
12. **黑盒工具覆盖率统计** — 从 SSE 事件中提取 ToolCall 名称
13. **黑盒 Token 累计验证** — 从 SSE Usage 事件中累加
14. **`LlmPrejudge` async 重构** — 真实复杂度评估

### P3（低 — 体验优化）

15. **`perception.diagnostics()` 实现** — tree-sitter ERROR 节点
16. **MCP 协议实现** — stdio/http transport
17. **Cache 命中率统计** — 从 provider 响应提取