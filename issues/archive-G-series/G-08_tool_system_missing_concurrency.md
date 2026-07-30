# G-08: 工具系统缺少并发安全判定 + 流式执行

> 优先级：P1（工具执行效率和安全缺陷）
> 创建日期：2026-07-29
> 关联：参考 claude-code §1 StreamingToolExecutor

## 问题

当前工具执行是纯串行的——一个 turn 中的多个 tool_use 必须逐个执行。缺少 claude-code 验证过的并发安全判定机制：

1. **无 `is_concurrency_safe` 判定**：所有工具被视为非并发安全，无法并行
2. **无 `is_read_only` 标记**：无法区分只读工具和写工具
3. **无流式执行**：streaming 期间收到 tool_use 必须等 stream 结束才能执行
4. **无错误级联策略**：一个工具失败不会区分级联还是独立失败

## 证据

`crates/alfred-core/src/tool.rs` — `Tool` trait 无并发安全字段：
```rust
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn describe(&self) -> &str;
    fn input_schema(&self) -> &serde_json::Value;
    async fn call(/* ... */) -> Result<ToolResult, ToolError>;
    // ↑ 无 is_concurrency_safe() / is_read_only() 方法
}
```

`crates/alfred-core/src/agent_loop.rs` — tool dispatch 串行执行：
```rust
// tool_use_blocks 逐个 await，无并发
for tool_use in &tool_uses {
    let result = tool.call(ctx, input).await;
    // ...
}
```

## 与参考产品对照

### claude-code StreamingToolExecutor

`services/tools/StreamingToolExecutor.ts`：

**并发安全工具可并行执行**：
- `Read` / `Glob` / `Grep` / `WebFetch` / `WebSearch`: `isConcurrencySafe: () => true` + `isReadOnly: () => true`
- `Bash`: `isReadOnly = isConcurrencySafe`（只读命令才并发，写命令串行）
- `Write` / `Edit` / `Agent`: `isConcurrencySafe: () => false`

**流式执行**：
- streaming 期间收到并发安全 tool_use → 立即异步执行（不等 stream 结束）
- 非并发安全 tool_use → 加入 queued 列表，等 stream 结束后串行执行
- 结果按接收顺序缓冲发射，不乱序

**Bash 的 isReadOnly 动态判定**：
- 解析命令是否含写操作（`>` `>>` `|` `rm` `mv` `cp` `mkdir` 等）
- 含写操作 → `isConcurrencySafe = false`
- 只读命令（`ls` `cat` `grep` `find`）→ `isConcurrencySafe = true`

**错误级联策略**：
- 只级联 Bash 错误，不级联 Read/WebFetch 错误——避免独立工具误杀

### metacodes

工具系统有 `deferred` 标记：`WebSearch`/`WebFetch`/`KgRecall`/`KgRemember` 为 deferred，不进 system prompt，按需加载。

### pi

`splitDeferredTools` 按历史消息中的 `addedToolNames` 分流工具，支持运行时工具自扩展。

## 影响

- **性能差**：一个 turn 中 3 个 `Read` 调用串行执行，而 claude-code 可并行
- **大结果落盘缺失**：无 400KB 阈值 + 200KB 预算 + newline 截断机制
- **错误处理粗糙**：一个工具失败可能不必要地中止整个 turn

## 修复方案

1. `Tool` trait 新增两个方法：
   ```rust
   fn is_concurrency_safe(&self) -> bool { false }  // 默认非并发
   fn is_read_only(&self) -> bool { false }          // 默认非只读
   ```
2. 只读工具（`Read`/`Glob`/`Grep`/`WebSearch`/`WebFetch`）override 为 `true`
3. `Bash` 工具动态判定：解析命令是否含写操作
4. AgentLoop 的 tool dispatch 改为：
   - 并发安全工具 → `tokio::join!` 并行执行
   - 非并发安全工具 → 串行执行
   - 结果按 tool_use 接收顺序排序
5. 错误级联：只级联写工具错误，不级联只读工具错误
6. 大结果落盘：tool result 超过 400KB 时写入临时文件，返回文件路径 + 前 200KB 预览

## 验收

- 一个 turn 中 3 个 `Read` 调用并行执行（总耗时 ≈ 最慢的一个，非三个之和）
- `Bash("ls")` 并发执行，`Bash("rm file.txt")` 串行执行
- `Read` 失败不影响同 turn 中其他 `Grep` 的执行
- tool result 超过 400KB 时返回文件路径而非完整内容
- 白盒测试验证并发安全判定和顺序保证