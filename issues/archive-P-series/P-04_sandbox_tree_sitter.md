# P-04: alfred-sandbox 无 tree-sitter AST，正则近似

> 优先级：P1
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-04

## 问题

设计要求 tree-sitter AST 分析 + dangerousPatterns + quoteContext + compoundStructure，实际只用自写的 `regex_lite` + 子串匹配。workspace 无 `tree-sitter` 依赖。

## 证据

- `crates/alfred-sandbox/src/patterns.rs:4` — `不依赖 tree-sitter（B2 范围内做正则/子串级 AST 近似，tree-sitter 集成在 Wave 4 D2）`
- `patterns.rs:161-163` — `regex_lite` 是自写的非通用 regex 引擎，仅满足内置几条 pattern
- 无 quoteContext（引号上下文分析）、无 compoundStructure（复合命令结构分析）
- `Cargo.toml` workspace 无 `tree-sitter`

## 影响

沙箱安全分析靠子串/正则，可被以下手段绕过：
- 引号嵌套：`r"m 'rf'"` 拼接
- 变量拼接：`a="-rf"; rm $a`
- base64 编码：`echo "cm0gLXJmIC8=" | base64 -d | sh`
- 子shell：`$(rm -rf /)`

GAP_ANALYSIS 第 24 项标 ✅ 并注明"bash-ast feature 为后续增强"——但设计里 AST 是核心不是增强。

## 修复方案

1. 引入 `tree-sitter-bash`（及 `tree-sitter-powershell` 若需）
2. `patterns.rs` 新增 `ast_analyze` 入口：parse 命令 → 遍历 AST → 检测 quoteContext / compoundStructure
3. 现有 `dangerousPatterns` 保留作为快速预筛，AST 作为精确判定层
4. 删除 `regex_lite`，改用 `regex` crate 或直接 AST 判定
5. 新增绕过测试用例（引号/变量/base64/子shell）

## 验收

- 常见绕过手法被拦截
- 现有 dangerous pattern 仍能命中
- `cargo test -p alfred-sandbox` 全绿