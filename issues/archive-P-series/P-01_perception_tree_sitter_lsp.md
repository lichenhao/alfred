# P-01: alfred-perception LSP/tree-sitter 完全未实现

> 优先级：P0
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-01

## 问题

`ARCHITECTURE.md` §14.3 设计要求 LSP + tree-sitter 多语言 AST，实际实现完全是正则 + 文件扫描的简化版。workspace 依赖里根本没有 `tree-sitter` 和 `lsp-types`。

## 证据

| 能力 | 设计 | 实现 | 文件:行 |
|---|---|---|---|
| LSP | 多语言符号/定义/引用/诊断 | `lsp_status()` 硬返回 `Unavailable`；`diagnostics()` 返回空 Vec | `crates/alfred-perception/src/engine.rs:127-149` |
| AST | tree-sitter 多语言 | 按行 split + `starts_with("fn ")` 前缀判断 | `crates/alfred-perception/src/ast.rs:1-66` |
| 符号 | 多语言 | 仅 Rust，8 个正则 pattern | `crates/alfred-perception/src/symbols.rs:3,21-58` |
| CallGraph | LSP+AST 合成 | 正则找 fn + 花括号计数 + `contains` | `crates/alfred-perception/src/callgraph.rs:1-3,44-63` |
| 依赖 | tree-sitter, lsp-types | Cargo.toml 只有 `regex` | `crates/alfred-perception/Cargo.toml` |

代码自述：
- `lib.rs:3` — `Wave 2 B4：不依赖 tree-sitter / LSP`
- `symbols.rs:3` — `当前仅支持 Rust 语法（Wave 2 范围）。Wave 3 引入 tree-sitter 后将被替换`

## 影响

感知系统是 agent "嗅觉"核心，当前等于无嗅觉。`definitions`/`references` 靠全量扫描 + 子串匹配，误报率高、无跨语言能力。CallGraph 无法识别方法调用、宏调用、闭包调用。

## 修复方案

见审计报告 §4.2。要点：
1. workspace 引入 `tree-sitter` + rust/python/typescript grammar + `lsp-types`
2. `ast.rs` 改用 tree-sitter parse，递归生成 `AstNode` 树
3. `symbols.rs` 改用 tree-sitter Query，每语言一套 symbol query
4. `callgraph.rs` 基于 AST function body 子树查 call_expression
5. 新增 `lsp.rs`，LSP Ready 时优先走 LSP，否则降级 AST
6. 首版可只做 AST 降级路径，LSP 作为 feature flag

## 验收

- `cargo test -p alfred-perception` 全绿
- 符号提取能识别 Python `def`/`class` 和 TS `function`/`interface`
- AST 有真实 children 层级（非按行叶子）
- CallGraph 能识别方法调用（`obj.method()`）