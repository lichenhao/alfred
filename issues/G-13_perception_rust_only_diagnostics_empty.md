# G-13: 感知系统仅支持 Rust + diagnostics 空实现 + 无 LSP 集成

> 优先级：P1（感知能力严重不足）
> 创建日期：2026-07-29
> 关联：P-01（perception tree-sitter/LSP）；P-13（perception 存储分层）

## 问题

感知系统 (`alfred-perception`) 存在三个主要缺陷（P-01/P-13 已覆盖部分，本 issue 补充未覆盖的 gap）：

1. **仅支持 Rust**：tree-sitter grammar 只有 Rust，无法感知 TS/Python/Go/Java 等语言
2. **diagnostics 空实现**：`engine.rs:235-237` 返回 `Ok(Vec::new())`，伪装有诊断能力
3. **无 LSP 集成**：`ast()` 返回 `Err(LspUnavailable)`，无任何 LSP 客户端实现

## 证据

### 仅 Rust grammar

`crates/alfred-perception/src/engine.rs` — tree-sitter 解析仅注册 Rust grammar：
```rust
// 仅 tree-sitter-rust
// 无 tree-sitter-typescript / tree-sitter-python / tree-sitter-go 等
```

### diagnostics 空实现

`crates/alfred-perception/src/engine.rs:235-237`:
```rust
async fn diagnostics(&self, _path: &Path) -> Result<Vec<Diagnostic>, PerceptionError> {
    Ok(Vec::new())  // ← 伪装有诊断能力，实际返回空
}
```

### 无 LSP 客户端

`ast()` 方法返回 `Err(PerceptionError::LspUnavailable)` — 无任何 LSP 服务器连接、初始化、通信实现。

## 与参考产品对照

- **claude-code**：通过 `Read` 工具 + Bash 工具间接获得代码感知，有 `CodeMap` 工具
- **metacodes**：有 `CodeMap` 工具（`src/tools.zig:76-87`），基于 tree-sitter 多语言
- **pi**：通过 `Read` + `Grep` + `Glob` 组合实现代码理解

## 影响

- **多语言项目无法感知**：TS/Python/Go 项目的代码结构、符号、引用关系无法获取
- **诊断能力为零**：agent 无法获取编译错误、lint 警告，需要通过 Bash 运行编译器
- **LSP 能力为零**：无 go-to-definition / find-references / hover / completion

## 修复方案

1. **多语言 grammar**（P-01 已规划，此处强调优先级）：
   - 添加 tree-sitter-typescript / tree-sitter-python / tree-sitter-go / tree-sitter-java
   - 按文件扩展名自动选择 grammar
2. **diagnostics 实现或移除**：
   - 选项 A：通过 Bash 运行 `cargo check` / `tsc --noEmit` / `pylint` 获取诊断
   - 选项 B：返回 `Err(PerceptionError::DiagnosticsUnavailable)` 而非 `Ok(vec![])`
3. **LSP 客户端**（长期）：
   - 实现 LSP 客户端（JSON-RPC over stdio）
   - 支持 `textDocument/definition` / `textDocument/references` / `textDocument/hover`
   - 按语言启动对应 LSP server（rust-analyzer / tsserver / gopls）

## 验收

- 能解析 TS/Python/Go 文件的 AST 和符号
- `diagnostics()` 返回真实诊断或 `Err`，不返回空 vec 伪装
- LSP 客户端能连接 rust-analyzer 并返回 go-to-definition 结果
- `rg "Ok\(Vec::new\(\)\)" crates/alfred-perception/src/` 零匹配