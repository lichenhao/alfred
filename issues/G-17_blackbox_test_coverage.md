# G-17: 黑盒测试覆盖严重不足 — 未覆盖 CLAUDE.md §2.4 必须项

> 优先级：P0（违反 CLAUDE.md §2.4）
> 创建日期：2026-07-29
> 关联：CLAUDE.md §2.3/§2.4

## 问题

CLAUDE.md §2.4 明确要求黑盒测试必须覆盖 7 个领域，当前 `benches/eval/tests/` 中的黑盒测试覆盖严重不足。

## 证据

### CLAUDE.md §2.4 要求 vs 实际覆盖

| 必须覆盖项 | 要求 | 当前状态 |
|-----------|------|---------|
| 多轮对话时序和事件生命周期 | 完整无丢失 | ❌ 无测试 |
| SSE 事件格式规范 | event name + data 含 trace_id/timestamp | ❌ 无测试 |
| 工具调用覆盖率 | 所有工具 | ❌ 仅少量 |
| Token 使用量和 cache 命中 | 验证 usage 数据 | ❌ 无测试 |
| 多 session 并发和租户隔离 | 跨租户隔离 | ❌ 无测试 |
| interrupt/steer/followup 注入 | 事件流验证 | ❌ 无测试 |
| Swarm goal 执行事件流 | 完整生命周期 | ❌ 无测试 |

### benches/eval 依赖检查

CLAUDE.md §2.3 要求黑盒测试**禁止依赖任何 `alfred-*` crate**，只允许 `serde`/`serde_json`/`tokio`/`reqwest`/`tempfile`/`toml`/`futures` 等通用 crate。

## 与参考产品对照

- **claude-code**：有完整的集成测试，通过子进程 + stdout 检查验证
- **metacodes**：有 `suspend.json` 完整 schema 验证 + session 恢复测试
- **pi**：有 `ExtensionUIContext` RPC 协议测试 + session tree 测试

## 影响

- **无法验证事件生命周期**：缺少 TurnStart/TurnEnd 等（G-03）无法测试
- **无法验证 SSE 格式**：缺少 EventEnvelope 无法测试
- **无法验证多租户隔离**：跨租户操作可能泄漏
- **无法验证 injection**：steer/interrupt/followup 可能不工作
- **回归风险高**：无黑盒测试保护，改动可能引入未发现的回归

## 修复方案

1. **多轮对话测试**：
   - CLI: `alfred -p "remember the number 42" --cwd <dir>` → 再发一条 "what number?" → 验证 LLM 引用 42
   - Server: `POST /sessions/:id/message` 连续两条 → 验证第二条响应引用第一条
2. **SSE 事件格式测试**：
   - `GET /sessions/:id/events` → 解析 SSE 流 → 验证每个事件含 `trace_id`/`timestamp`/`turn_index`
   - 验证事件类型区分（`event:` 行）
3. **工具调用覆盖率测试**：
   - 每个内置工具至少一个黑盒测试
   - 验证工具结果出现在 SSE 事件流中
4. **Token usage 测试**：
   - 验证 SSE 事件中有 `Usage` 事件
   - 验证 usage 数据含 input/output/cache tokens
5. **多 session 并发 + 租户隔离测试**：
   - 两个 tenant 并发创建 session → 互不干扰
   - tenant A 尝试访问 tenant B 的 session → 拒绝
6. **Injection 测试**：
   - `POST /sessions/:id/steer` → 验证 `SteerInjected` 事件
   - `POST /sessions/:id/interrupt` → 验证 `InterruptProcessed` 事件
   - `POST /sessions/:id/followup` → 验证 `FollowUpStarted` 事件
7. **Swarm goal 测试**：
   - `POST /goals` → 验证 `GoalStarted`/`TaskAssigned`/`TaskCompleted`/`GoalCompleted` 事件序列

## 验收

- `benches/eval/tests/` 中有覆盖以上 7 个领域的黑盒测试
- `benches/eval/Cargo.toml` 的 `[dependencies]` 中无任何 `alfred-*` crate
- 所有黑盒测试通过 `cargo test -p benches-eval`
- 测试通过子进程 `Command::new("alfred")` 和 `reqwest` HTTP 请求交互