# CLAUDE.md — alfred 项目强制规约

> 本文件适用于整个 alfred 仓库。所有 AI agent 和人类开发者必须遵守。

---

## 1. 禁止伪实现绕过功能逻辑

### 1.1 铁律

**生产代码（`crates/*/src/` 中非 `#[cfg(test)]` 的代码）严禁用伪实现绕过、跳过功能逻辑。**

禁止的行为：
- 用返回硬编码空值（`Ok(vec![])`、`Ok(0)`、`Ok(true)`、`Ok(())`）来伪装功能已实现
- 用 `NoopXxx`/`MockXxx`/`FakeXxx`/`StubXxx` 结构体填充 trait 实现来"满足编译"
- 用写文件、打印日志等侧面行为冒充核心逻辑（如 `BaseAgent::run()` 用 `fs.write` 占位而不调 LLM）
- 用硬编码值（如 `Complexity::Moderate`）冒充动态计算结果

**命名不是核心问题**——一个叫 `DefaultMemoryEngine` 的结构体如果所有方法返回空，同样是违规的。核心问题是：**代码执行到该路径时，逻辑被静默跳过，调用方无法察觉功能缺失。**

### 1.2 功能延后的正确做法

当功能确实需要延后实现时，必须让代码**执行到该路径时立即报错**，而非静默返回假结果：

- **使用 `todo!()`**：Rust 标准宏，执行到此处立即 panic，消息清晰。这是延后实现的标准标记方式
- **使用 `unimplemented!()`**：同 `todo!()`，用于表示"此分支暂未实现"
- **使用 `Err(NotImplemented)`**：如果 trait 签名要求返回 Result，返回包含 "not implemented" 语义的错误
- **在 `Cargo.toml` 中不注册该模块**：如果整个模块未实现，不应在 workspace 中注册它

**绝对不允许**的状态：代码编译通过、运行不报错、但功能逻辑被跳过。这种状态比编译失败更危险，因为它制造了"功能可用"的假象。

### 1.3 trait 默认实现的边界

- trait 定义中可以提供默认方法，但仅当该默认实现**有真实的语义意义**（如 `EventSink` trait 的 `enter_span` 默认返回随机 UUID，是真实逻辑而非跳过）
- 不允许 trait 默认实现返回空值来"满足签名"——如果默认实现没有真实语义，应该不提供默认实现，强制 impl 方实现
- `Capabilities::minimal()` 不允许用空实现填充 7 个核心能力。应改为 builder 模式，强制调用方注入每个实现

### 1.4 测试中的 mock

- 白盒测试中的 mock 实现必须在 `#[cfg(test)]` 下，不导出到生产代码
- 测试辅助文件（如 `test_support.rs`）必须 `#![cfg(test)]`
- mock 结构体命名格式：`MockXxx`（仅在 `#[cfg(test)]` 下）

### 1.5 已知违规清单（需修复）

> **最新状态见 `docs/audit/ALFRED_AUDIT.md`**。历史 issue 已归档至 `issues/archive-G-series/` 与 `issues/archive-P-series/`；历史审计报告归档至 `docs/archive/audit-reports/`。

以下违规已修复（勿回退）：
- ~~`Capabilities::minimal()` 填充 7 个 Noop~~ → 已改为 `Capabilities::builder()` 强制注入（G-01）
- ~~CLI/server 用 Noop perception/verification~~ → 已装配真实引擎（G-21/G-22）
- ~~SSE 事件缺生命周期变体~~ → 已补充完整（G-03）
- ~~多租户硬编码 `"default"`~~ → tenant_id 已贯通（G-15）
- ~~AgentTool 未注册~~ → 已注册（G-04）
- ~~权限 scope 全硬编码 `Exec`~~ → 已按工具类型精确映射（E-01，v8 修复）
- ~~RiskLevel 全硬编码 `Medium`~~ → 已按工具 5 级分类（E-02，v8 修复）
- ~~Plan 模式空壳~~ → 已接入工具过滤 + 提示注入（E-03，v8 修复）
- ~~overflow 误判（NetworkFailure→compact）~~ → 已独立分流（E-04，v8 修复）
- ~~NullUsageSink 硬编码~~ → CostBudgetGuard 已独立工作（E-05，v8 修复）
- ~~LSP 状态误导（Ready）~~ → 已诚实回退 Unavailable（E-06，v8 修复）
- ~~StdioMcpRegistry/SqliteMemoryEngine/WebSearch/WebFetch/Skill 未接入~~ → 已接入生产（D-01/05/06/07，v8 修复）

当前仍需修复的项（详见 v9 审计 §8）：
- **E-07**：`agent_loop.rs:265` 的 `loop` 永不循环（clippy `never_loop` error，阻断 `cargo clippy`）
- **T-03**：`LlmPrejudge` 硬编码返回 `Complexity::Moderate`（灰区违规，违反 §1.1——该铁律以 `Complexity::Moderate` 为反例）
- **L-01**：`cargo clippy --workspace` 有 1 error + ~20 warning（never_loop + unnecessary_cast + eprintln 等）
- **N-04**：`alfred continue <id>` 加载 session 后未接入 `run_headless`（半接入）
- **N-01**：`AccumulatingUsageSink` 被 provider 写入但结果从不读取（双通道冗余）

---

## 2. 黑盒测试铁律

### 2.1 定义

**黑盒测试**：只通过项目构建的产出物（`target/debug/alfred` 二进制）与系统交互，不引用任何 `alfred-*` crate 作为依赖。

### 2.2 两种交付模式

项目最终交付物只有两种工作方式：

1. **CLI 模式**：`alfred -p "prompt" --cwd <dir>` — 单 session 命令行对话
2. **Server 模式**：`alfred serve --port <port>` — HTTP/SSE 多 session 服务

**所有黑盒测试围绕这两种模式进行。**

### 2.3 黑盒测试规则

- **禁止依赖任何 `alfred-*` crate**：`benches/eval/Cargo.toml` 的 `[dependencies]` 中不允许出现 `alfred-server`、`alfred-core`、`alfred-proto` 等
- **只允许依赖**：`serde`、`serde_json`、`tokio`、`reqwest`、`tempfile`、`toml`、`futures` 等通用 crate
- **交互方式**：
  - CLI 模式：子进程 `Command::new("alfred")` + 检查 stdout/stderr + 检查工作目录文件
  - Server 模式：`reqwest` HTTP 请求 + SSE 流解析 + 检查工作目录文件
- **验证方式**：文件系统 + stdout + HTTP 响应 + SSE 事件流。不检查内部状态

### 2.4 黑盒测试必须覆盖

- 多轮对话时序和事件生命周期完整（无丢失疏漏）
- SSE 事件格式规范（event name 区分类型、data 含 trace_id/timestamp）
- 工具调用覆盖率
- Token 使用量和 cache 命中
- 多 session 并发和租户隔离
- interrupt/steer/followup 注入事件流
- Swarm goal 执行事件流

---

## 3. 白盒测试规则

### 3.1 定义

**白盒测试**：直接调用 `alfred-*` crate 的内部 API，用于验证单个模块的正确性。

### 3.2 规则

- 白盒测试放在 `crates/*/tests/` 或 `crates/*/src/` 的 `#[cfg(test)]` 模块中
- 白盒测试中的 mock 实现必须在 `#[cfg(test)]` 下，不导出到生产代码
- 白盒测试用于验证内部逻辑，**不能替代黑盒测试**
- 每个生产代码修复必须有对应的白盒测试验证

---

## 4. 事件规范

### 4.1 SSE 事件格式

每个 SSE 事件必须是：

```
event: <EventType>
data: <EventEnvelope JSON>
```

其中 `EventEnvelope` JSON 结构：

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

### 4.2 必须的事件变体

AgentEvent 包含以下生命周期事件（已实装）：

- `LoopStarted` — AgentLoop 启动
- `LoopEnded` — AgentLoop 结束
- `TurnStart { turn_index }` — 一轮 LLM call 开始
- `TurnEnd { turn_index }` — 一轮 LLM call 结束
- `UserMessageReceived { text }` — 收到用户消息
- `ToolCallStart { tool_name, tool_use_id }` — 工具开始执行
- `ToolCallEnd { tool_use_id, success }` — 工具执行完成

### 4.3 事件时序保证

一个完整的 turn 事件序列：

```
TurnStart → UserMessageReceived → MessageStart → MessageDelta* → MessageStop
  → [ToolCallStart → ToolCall → ToolResult → ToolCallEnd]*
  → Usage → TurnEnd
```

---

## 5. 编译期强制约束

### 5.1 禁止 unsafe

**全项目禁止 `unsafe` 代码。** 通过 `Cargo.toml` 的 `[workspace.lints.rust]` 中 `unsafe_code = "forbid"` 在编译期强制——任何 `unsafe` 块都会导致编译失败。

- 不允许 `unsafe { ... }` 块
- 不允许 `unsafe fn` 声明
- 不允许 `unsafe impl` 实现
- 不允许 `unsafe trait` 声明
- 如果依赖的第三方 API 需要 unsafe 调用，封装在独立的安全函数中，并在注释中说明安全性论证

### 5.2 workspace lint 配置

`Cargo.toml` 中配置了 workspace 级 lint，所有 crate 通过 `[lints] workspace = true` 继承：

```toml
[workspace.lints.rust]
unsafe_code = "forbid"       # 编译期禁止 unsafe
dead_code = "warn"           # 死代码警告
unused_imports = "warn"      # 未使用导入
unused_variables = "warn"    # 未使用变量
unused_mut = "warn"          # 不必要的 mut
unused_assignments = "warn"  # 未使用赋值

[workspace.lints.clippy]
todo = "warn"                # todo!() 需要尽快替换
unimplemented = "warn"       # unimplemented!() 需要尽快替换
unwrap_used = "warn"         # 禁止 unwrap()——用 expect() 或 ? 处理
expect_used = "warn"         # expect() 也要尽量减少
panic = "warn"               # 不允许 panic!()——用 Result 错误处理
dbg_macro = "warn"           # 不允许 dbg!()
print_stdout = "warn"        # 不允许 println!()（用 tracing 或 UiSink）
print_stderr = "warn"        # 不允许 eprintln!()
allow_attributes = "warn"    # 警告 #[allow] 绕过
```

### 5.3 编译要求

- `cargo build --workspace` 零 error、零 warning
- `cargo test --workspace` 零 failure
- 如果 warning 来自测试代码（`tests/` 目录），可接受不修复（测试代码不打包到生产产物）

---

## 6. 代码风格

### 6.1 Dead Code

- 不允许 `#[allow(dead_code)]`，用 `#[expect(dead_code)]` 仅当逻辑上必须保留
- 死代码必须删除，不保留"未来可能用到"的代码

---

## 7. 环境约束

- **Rust 1.97.1**，Edition 2024，MSRV 1.85
- **PowerShell**：不支持 `&&`，用 `;` 分隔命令
- **PATH**：每个 Bash 命令需 `$env:PATH = "C:\Users\Ryota\.cargo\bin;$env:PATH"` 前缀
- **Cargo mirror**：USTC sparse registry（~/.cargo/config.toml）
- **`std::env::set_var`** 在 Edition 2024 中是 `unsafe`，已被 `forbid(unsafe_code)` 禁止——改用直接传参而非环境变量
- **文件编码（强制）**：仓库内所有文本文件（`.md`/`.rs`/`.toml`/`.json`/`.yaml`/`.txt` 等）必须使用 **UTF-8 without BOM** 编码
  - UTF-8 with BOM 的 `EF BB BF` 头会干扰 shell 脚本 shebang、Unix 工具链、部分编译器，**禁止添加 BOM**
  - 仓库内不应出现任何带 BOM 的文件：`$bytes[0..2]` 不应为 `EF BB BF`
  - **禁止使用** `Set-Content`/`Out-File` 等 PowerShell 命令写入含中文的文件——PowerShell 默认使用系统编码（GBK），会编码损坏
  - **必须使用** `Write` 工具（自动 UTF-8 无 BOM）或 `[System.IO.File]::WriteAllBytes()` 写入纯 UTF-8 内容
  - 读取含中文的文件时必须显式指定编码：`Get-Content -Encoding UTF8`，否则 PowerShell 默认用 GBK 解码导致乱码
  - 批量去除已有 BOM：
    ```powershell
    Get-ChildItem -Recurse -File -Include "*.md","*.rs","*.toml","*.json","*.yaml","*.txt" | ForEach-Object {
        $c = [System.IO.File]::ReadAllBytes($_.FullName)
        if ($c.Length -ge 3 -and $c[0] -eq 0xEF -and $c[1] -eq 0xBB -and $c[2] -eq 0xBF) {
            [System.IO.File]::WriteAllBytes($_.FullName, $c[3..($c.Length-1)])
        }
    }
    ```

---

## 8. Git 规约

- 不主动 `git commit` 或创建分支，除非明确要求
- 不修复无关的 bug 或失败的测试
- 变更保持最小化，聚焦当前任务