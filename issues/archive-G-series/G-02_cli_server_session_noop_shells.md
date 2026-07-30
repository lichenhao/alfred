# G-02: CLI/Server 会话空壳 — HeadlessSess/ProdSess/AllowAllPerm/NoopSandbox

> 优先级：P0（违反 CLAUDE.md §1.1 铁律）
> 创建日期：2026-07-29
> 关联：CLAUDE.md §1.3 已知违规清单；G-01

## 问题

CLI 模式 (`headless.rs`) 和 Server 模式 (`engine.rs`) 的生产代码中各自定义了空壳会话/权限/沙箱结构体，导致：
- **多轮对话历史完全丢失**：`append_message` 返回 `Ok(0)`，消息追加后被丢弃
- **权限检查形同虚设**：`AllowAllPerm` 永远返回 `Allow`
- **沙箱验证全部放行**：`NoopSandbox` 所有验证返回 `Ok(())`

## 证据

### CLI 模式 — `crates/alfred-cli/src/headless.rs`

**HeadlessSess** (L335-347):
```rust
async fn append_message(&self, _m: Message) -> Result<usize, SessionError> { Ok(0) }  // 消息丢弃
async fn active_messages(&self) -> Result<Vec<Message>, SessionError> { Ok(vec![]) }  // 历史为空
async fn estimate_tokens(&self) -> Result<u32, SessionError> { Ok(0) }                // token 为 0
```

**AllowAllPerm** (L350-358):
```rust
async fn check(&self, _r: &PermissionRequest, _c: &Capabilities) -> Result<PermissionDecision, PermissionError> {
    Ok(PermissionDecision::Allow)  // 永远允许
}
```

**NoopSandbox** (L360-367):
```rust
async fn validate_path(&self, _p: &Path, _m: AccessMode) -> Result<(), SandboxError> { Ok(()) }
async fn validate_command(&self, _c: &CommandSpec) -> Result<(), SandboxError> { Ok(()) }
async fn validate_network(&self, _h: &str) -> Result<(), SandboxError> { Ok(()) }
```

L374-392 通过 `Capabilities::minimal()` 注入到生产 CLI 流程。

### Server 模式 — `crates/alfred-server/src/engine.rs`

**ProdSess** — 同样 `append_message→Ok(0)`, `active_messages→Ok(vec![])`
**AllowAllPerm** — 同 CLI
**NoopSandbox** — 同 CLI
**`new_mock()`** (L297) — 直接 `unimplemented!()`

## 与参考产品对照

- **claude-code**：Session 有完整的 JSONL 持久化，permission 有 4 选项对话框 + accept-session scope，sandbox 有 AST 安全分析
- **metacodes**：Session 有 suspend.json 完整 schema，permission 有 fail-safe deny + always_allow 持久化
- **pi**：SessionTree 有 parentId 树 + fork 整文件拷贝，UI 有 ExtensionUIContext 完整 RPC 协议
- **alfred 已有实现但未使用**：`alfred-infra` 有 `SqliteSessionStore`（WAL 持久化），`alfred-permission` 有 `DefaultPermissionEngine`（deny-first + protected paths），`alfred-sandbox` 有 `DefaultSandboxEngine`（路径穿越/命令/网络三层验证）—— **真实实现已存在但被空壳替代**

## 影响

- **CLI 多轮对话不可能工作**：每轮对话历史被丢弃，LLM 看不到之前的消息
- **Server 多轮对话不可能工作**：同上
- **安全防线全部失效**：任意文件读写、任意命令执行、任意网络访问
- **token 统计永远为 0**：budget 熔断器无法工作
- **已有真实实现被浪费**：`alfred-infra/permission/sandbox` 的真实实现未被接入

## 修复方案

1. `headless.rs` 的 `build_headless_caps()` 改用：
   - `SqliteSessionStore`（已在 `alfred-infra` 中实现）
   - `DefaultPermissionEngine`（已在 `alfred-permission` 中实现）
   - `DefaultSandboxEngine`（已在 `alfred-sandbox` 中实现）
2. `engine.rs` 的 `new_production()` 同上，删除 `ProdSess`/`AllowAllPerm`/`NoopSandbox`
3. 删除 `new_mock()` 中的 `unimplemented!()`
4. CLI 模式需要为 injection sender 创建可用通道（当前 sender 被 `let _ =` 丢弃）

## 验收

- CLI 模式 `alfred -p "hello" --cwd <dir>` 后再发一条消息，LLM 能看到上一轮对话
- `rg "AllowAllPerm|NoopSandbox|HeadlessSess|ProdSess" crates/*/src/` 零匹配（非 test 代码）
- 权限测试：尝试写 protected path（如 `~/.ssh`）被 Deny
- 沙箱测试：尝试路径穿越（如 `../../etc/passwd`）被拒绝