# G-09: Injection 通道一次性消费 — continue/steer 二次注入 panic

> 优先级：P1（运行时 crash 风险）
> 创建日期：2026-07-29
> 关联：参考 pi §2 steer/followUp 队列 backpressure

## 问题

`SessionChannel.build_injection()` 通过 `take()` 消费 mpsc receiver，**只能调用一次**。第二次调用（如 `continue_session` 在 `send_message` 之后）会 panic：`expect("build_injection called twice")`。

此外，CLI 模式和 Server 模式的 `new_production()` 中 injection sender 全部被 `let _ =` 丢弃，导致注入通道是"死"的。

## 证据

### build_injection 一次性消费

`crates/alfred-server/src/session_mgr.rs:61-85`:
```rust
pub fn build_injection(&self) -> InjectionChannels {
    let steer_rx = self.steer_rx.lock()
        .take()                              // ← take() 消费 Option
        .expect("build_injection called twice");  // ← 第二次 panic
    let follow_up_rx = self.follow_up_rx.lock()
        .take()
        .expect("build_injection called twice");
    let next_turn_rx = self.next_turn_rx.lock()
        .take()
        .expect("build_injection called twice");
    InjectionChannels {
        steer: steer_rx,
        interrupt: self.interrupt_cancel.clone(),
        follow_up: follow_up_rx,
        next_turn: next_turn_rx,
    }
}
```

### engine.start_run() 每次调用 build_injection

`crates/alfred-server/src/engine.rs` — `start_run()` 每次都调用 `channel.build_injection()`：
- 第一次 `send_message` → 正常
- 第二次 `continue_session` → **panic**

### CLI/Server injection sender 被丢弃

`crates/alfred-cli/src/headless.rs:124`:
```rust
let _ = session.injection().steer;  // sender 丢弃
let _ = session.injection().follow_up;  // sender 丢弃
```

`crates/alfred-server/src/engine.rs:276`:
```rust
let _ = caps_template.session.injection().steer;  // sender 丢弃
```

## 与参考产品对照

### pi 的 steer/followUp 双队列

`packages/coding-agent/src/core/agent-loop.ts`：

**QueueMode + backpressure**：
- steer 和 followUp 各有独立队列
- 队列有容量上限（backpressure）
- 队列可重复消费（非 take() 一次性）
- `processSteerQueue` 在 inter-turn gap 中 drain
- `processFollowUp` 在 run 结束后 drain

### metacodes

`agent_loop.zig` 的 injection 通道：
- steer 队列在 inter_turn_gap 中 drain（L234）
- follow_up drain 在 run 结束后（L190-227）
- next_turn drain 在 tool 完成后
- 通道可重复使用，非一次性消费

## 影响

- **continue 会 panic**：用户在对话后发 `continue` 命令，服务 crash
- **CLI 无法注入**：steer/interrupt/followup 在 CLI 模式完全不可用
- **Server caps_template injection 死通道**：`new_production()` 构建的 template 中 injection sender 被丢弃

## 修复方案

1. **build_injection 改为可重复调用**：
   - 不用 `take()` 消费 receiver
   - 用 `Mutex<Option<Receiver>>` 但在 build 后 clone 一个新 receiver（mpsc 不支持 clone）
   - 或改为 `tokio::sync::mpsc::Receiver` 持有在 `Arc<Mutex<>>` 中，build_injection 返回引用
   - 或每次 start_run 创建新的 mpsc channel，SessionChannel 持有 sender 端
2. **CLI/Server injection sender 保留**：
   - sender 端存储在 SessionChannel/HeadlessContext 中
   - 提供 `steer()`/`interrupt()`/`follow_up()` 方法
3. **参考 pi 的 QueueMode**：
   - 队列有容量上限（如 16）
   - 满时 `try_send` 返回错误，而非阻塞

## 验收

- `send_message` 后 `continue_session` 不 panic
- CLI 模式可通过 injection 通道发送 steer 请求
- Server 模式 `POST /sessions/:id/steer` 在 `send_message` 后仍可用
- 连续注入 16 条 steer 请求后第 17 条返回 `429 Too Many Requests`