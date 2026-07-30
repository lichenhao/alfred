# G-03: SSE 事件流不符合 EventEnvelope 规范 + 缺少 7 个生命周期事件

> 优先级：P0（违反 CLAUDE.md §4.1/§4.2）
> 创建日期：2026-07-29
> 关联：P-03（server SSE 简化）；P-14（事件溯源）

## 问题

当前 SSE 事件流存在三层严重缺陷：

1. **SSE 格式不含 EventEnvelope**：router 直接序列化 `AgentEvent` payload，缺少 `id`/`turn_index`/`trace_id`/`timestamp`/`type` 外层信封
2. **AgentEvent 缺少 7 个必需生命周期变体**：`LoopStarted`/`LoopEnded`/`TurnStart`/`TurnEnd`/`UserMessageReceived`/`ToolCallStart`/`ToolCallEnd` 全部缺失
3. **AgentLoop emit 丢弃 envelope 元数据**：即使构造了 envelope，emit 时只发送 payload

## 证据

### SSE 格式不规范

`crates/alfred-server/src/router.rs` SSE 推送直接序列化 `AgentEvent`：
```rust
// 当前：data: <AgentEvent JSON>
// 应为：data: <EventEnvelope JSON>
```

缺少 CLAUDE.md §4.1 要求的：
```json
{
  "id": 42,
  "turn_index": 3,
  "trace_id": "uuid-string",
  "timestamp": "2026-07-29T10:30:00.123Z",
  "type": "MessageDelta",
  "payload": { ... }
}
```

### 缺少生命周期事件变体

`crates/alfred-proto/src/event.rs` 中 `AgentEvent` 枚举缺少 CLAUDE.md §4.2 要求的：

| 必需事件 | 当前状态 |
|---------|---------|
| `LoopStarted` | ❌ 不存在 |
| `LoopEnded` | ❌ 不存在 |
| `TurnStart { turn_index }` | ❌ 不存在 |
| `TurnEnd { turn_index }` | ❌ 不存在 |
| `UserMessageReceived { text }` | ❌ 不存在 |
| `ToolCallStart { tool_name, tool_use_id }` | ❌ 不存在 |
| `ToolCallEnd { tool_use_id, success }` | ❌ 不存在 |

### AgentLoop emit 丢弃 envelope

`crates/alfred-core/src/agent_loop.rs` 的 emit 逻辑中，即使构造了包含 trace_id/timestamp 的 envelope，最终通过 `event_tx` 发送的只是 payload 部分，元数据被剥离。

### 事件时序不完整

CLAUDE.md §4.3 要求的完整 turn 序列：
```
TurnStart → UserMessageReceived → MessageStart → MessageDelta* → MessageStop
  → [ToolCallStart → ToolCall → ToolResult → ToolCallEnd]*
  → Usage → TurnEnd
```

当前实际只能产生：`MessageDelta* → ToolCall → Usage → Done`，缺失头尾包裹事件。

## 与参考产品对照

- **claude-code**：每个 tool use 有 `queued`→`executing`→`completed`/`yielded` 状态机，StreamingToolExecutor 按序缓冲发射
- **pi**：`agent-session-runtime` 有完整的 session lifecycle 事件，ExtensionUIContext 有 RPC JSONL 协议
- **metacodes**：AgentLoop 状态机有 7 continue point + 4 fuse，每个点都有 trace 事件

## 影响

- **黑盒测试无法验证事件生命周期**：缺少 TurnStart/TurnEnd 等，测试无法断言 turn 边界
- **SSE 客户端无法关联事件**：没有 trace_id 无法追踪同一请求的事件链
- **无法重放**：缺少 turn_index/timestamp 无法重建执行时序
- **调试困难**：无法定位事件在哪个 turn、哪个 tool call 发生

## 修复方案

1. `alfred-proto/src/event.rs` 新增 7 个 AgentEvent 变体
2. 新增 `EventEnvelope` 结构体：`id`/`turn_index`/`trace_id`/`timestamp`/`type`/`payload`
3. `AgentLoop` 在关键节点 emit 生命周期事件：
   - `run()` 开始 → `LoopStarted`
   - `run()` 结束 → `LoopEnded`
   - 每个 turn 开始 → `TurnStart { turn_index }`
   - 收到 user message → `UserMessageReceived { text }`
   - tool dispatch 前 → `ToolCallStart { tool_name, tool_use_id }`
   - tool dispatch 后 → `ToolCallEnd { tool_use_id, success }`
   - 每个 turn 结束 → `TurnEnd { turn_index }`
4. SSE router 包装 `EventEnvelope` 后序列化
5. emit 不再丢弃 envelope 元数据

## 验收

- SSE 流每个事件 `data:` 行含完整 `EventEnvelope` JSON（含 trace_id/timestamp/turn_index）
- 一个完整 turn 的事件序列包含 `TurnStart → ... → TurnEnd`
- tool call 的事件序列包含 `ToolCallStart → ToolCall → ToolResult → ToolCallEnd`
- 黑盒测试可解析 SSE 流并断言事件时序完整性