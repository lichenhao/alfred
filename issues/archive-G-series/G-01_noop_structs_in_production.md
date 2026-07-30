# G-01: 7 个 Noop 结构体违规进入生产代码

> 优先级：P0（违反 CLAUDE.md §1.1 铁律）
> 创建日期：2026-07-29
> 关联：CLAUDE.md §1.3 已知违规清单；P-14（事件溯源）

## 问题

`crates/alfred-core/src/` 中 7 个 Noop 结构体公开导出到生产代码，违反 CLAUDE.md §1.1 铁律"生产代码严禁包含 Mock/Noop/Fake/Stub 实现"。这些 Noop 不是 trait 的默认实现，而是独立结构体，通过 `lib.rs` 公开 re-export，被 `Capabilities::minimal()` 和 SDK builder 默认使用。

## 证据

| # | 结构体 | 文件:行 | 硬编码行为 |
|---|--------|---------|-----------|
| 1 | `NoopCompactor` | `capability.rs:131` | `should_compact→false`, `compact→Ok(Usage::zero())` |
| 2 | `NoopUsageSink` | `error.rs:15` | `report(){}` — 丢弃所有 usage 数据 |
| 3 | `NoopMcpRegistry` | `mcp.rs:80` | `list_servers→vec![]`, `call_tool→Err`, `register_server(){}` |
| 4 | `NoopMemoryEngine` | `memory.rs:76` | 11 个方法全返回空值，伪造 DAG id |
| 5 | `NoopPerceptionEngine` | `perception.rs:168` | 9 个方法全返回空 vec / `LspUnavailable` |
| 6 | `NoopEventSink` | `trace.rs:83` | 4 个方法空体 — 丢弃所有事件 |
| 7 | `NoopVerificationEngine` | `verification.rs:41` | `verify→Ok(0.0)`, `accept→Ok(false)` |

`lib.rs:43-55` 将以上全部公开 re-export。

`capability.rs:47-73` — `Capabilities::minimal()` 用 6 个 Noop 填充核心能力：

```rust
pub fn minimal(/* ... */) -> Capabilities {
    // ...
    compactor: Arc::new(NoopCompactor),
    usage_sink: Arc::new(NoopUsageSink),
    mcp: Arc::new(NoopMcpRegistry),
    memory: Arc::new(NoopMemoryEngine),
    perception: Arc::new(NoopPerceptionEngine),
    verification: Arc::new(NoopVerificationEngine),
    // ...
}
```

## 与参考产品对照

- **claude-code**：所有能力均为真实实现，无 Noop 结构体。compaction 有完整 5 级策略，verification 有 VERIFICATION_AGENT 完整实现。
- **metacodes**：所有 trait 有真实实现。compact 有 5 级降级，permission 有 fail-safe deny，无 Noop 模式。
- **pi**：ExtensionUIContext 等均为真实实现，工具系统有 deferred 加载。

## 影响

- **记忆/感知/验证/MCP/事件/Usage/Compaction 七大能力静默失效**：调用方不注入实现时，功能"看起来工作"但实际全部丢弃数据
- **SDK builder 默认 Noop**：`AlfredBuilder::build()` 不调用 `with_memory()` 等方法时，用户无感知地使用空壳
- **黑盒测试无法发现**：Noop 不报错，只返回空值，测试会误判功能正常

## 修复方案

1. **删除所有 7 个 Noop 结构体**，从 `lib.rs` 移除 re-export
2. `Capabilities::minimal()` 改为 builder 模式，强制调用方注入每个实现（CLAUDE.md §1.2）
3. SDK builder 的可选能力改为 `Option<Arc<dyn Trait>>`，使用前显式检查
4. trait 的合理"无操作"语义（如 `EventSink` 不落盘）改为 trait 默认方法，不命名为 Noop
5. 若某能力确实可选，在 AgentLoop 中 `Option::is_none()` 时跳过相关逻辑并记录 warning

## 验收

- `rg "Noop" crates/*/src/ --type rust` 在非 `#[cfg(test)]` 代码中零匹配
- `cargo build --workspace` 零 warning
- `Capabilities::minimal()` 不存在或改名为 `Capabilities::new()` 且不接受 Noop 参数