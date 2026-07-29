# G-18: UI 交互事件类型错误 + Permission dialog 未实现

> 优先级：P2（UI 交互不完整）
> 创建日期：2026-07-29
> 关联：G-04（AskUser 假实现）；参考 claude-code §8；pi §5

## 问题

UI 交互系统有两个缺陷：

1. **UiSink.interact 推送错误事件类型**：`ServerUiSink.interact()` 推送 `AgentEvent::MessageDelta` 而非 `AgentEvent::UiPending`，客户端无法区分 UI 请求和消息
2. **Permission dialog 未实现**：缺少 claude-code 的 4 选项权限对话框（accept-once/accept-session/reject）+ bash prefix rule

## 证据

### UiSink.interact 事件类型错误

`crates/alfred-server/src/engine.rs:106-108`:
```rust
async fn interact(&self, req: UiRequest) -> UiResponse {
    // 推送 MessageDelta 而非 UiPending
    let _ = self.event_tx.send(AgentEvent::MessageDelta {
        text: format!("[ui_request: {:?}]", req),
    }).await;
    // ...
}
```

### 无 Permission dialog

`crates/alfred-core/src/ui.rs` — `UiSink` trait 仅 2 个方法：
```rust
pub trait UiSink: Send + Sync {
    async fn interact(&self, req: UiRequest) -> UiResponse;
    fn supports_interaction(&self) -> bool;
}
```

无 permission dialog schema、无 accept-session scope、无 bash prefix rule。

## 与参考产品对照

### claude-code Permission Options

**Bash Permission** (`bashToolUseOptions.tsx`)：
- `yes` — 简单确认
- `yes-apply-suggestions` — Haiku 生成的建议
- `yes-prefix-edited` — 可编辑前缀规则（如 `npm run:*`）
- `yes-classifier-reviewed` — 分类器审查
- `no` — 拒绝

**File Permission** (`permissionOptions.tsx`)：
- `accept-once` — 单次确认
- `accept-session` (claude-folder) — 项目级持久
- `accept-session` (global) — 全局持久
- `reject` — 拒绝

**AskUserQuestion schema** (`AskUserQuestionTool.tsx`)：
- `header` (max 12 chars)
- `question`
- `options` (2-4 个，含 label + description)
- `multiSelect`

### pi ExtensionUIContext

- 完整的 RPC JSONL 协议
- `createDialogPromise` — 异步对话框
- 支持多种 UI 交互类型

## 影响

- **客户端无法区分 UI 请求**：MessageDelta 事件被当作普通消息显示
- **权限交互不完整**：用户无法选择 accept-session 持久化权限
- **无 bash prefix rule**：每次 `npm run *` 都需要确认

## 修复方案

1. **新增 `UiPending` 事件类型**：
   - `AgentEvent::UiPending { request: UiRequest }`
   - `ServerUiSink.interact()` 推送 `UiPending` 而非 `MessageDelta`
2. **Permission dialog schema**：
   ```rust
   pub enum PermissionChoice {
       AcceptOnce,
       AcceptSession { scope: PermissionScope },
       Reject,
   }
   pub enum PermissionScope {
       Project,  // .claude/ 目录
       Global,   // ~/.claude/ 目录
   }
   ```
3. **Bash prefix rule**：
   - `yes-prefix-edited` → 生成 `PermissionRule` 如 `Bash("npm run:*") → Allow`
   - 持久化到项目或全局配置
4. **AskUserQuestion 完整 schema**：
   - 参考 G-04 的 AskUser 工具修复

## 验收

- `UiSink.interact()` 推送 `UiPending` 事件，客户端可区分
- 权限对话框有 3+ 选项（accept-once/accept-session/reject）
- `accept-session` 后同类操作不再弹窗
- bash prefix rule 持久化后 `npm run *` 系列命令自动放行