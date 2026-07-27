# P-09: alfred-verification LLM Judge 占位 + NoSyntaxError 启发式

> 优先级：P2
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-09

## 问题

LLM Judge 是 advisory-only 占位（不调用 LLM）；NoSyntaxErrorCheck 靠子串扫描 + 括号计数。

## 证据

- `crates/alfred-verification/src/engine.rs:10` — `LLM Judge：当前为 advisory-only 占位实现（不实际调用 LLM）`
- `crates/alfred-verification/src/checks.rs:153` — `Wave 2 B5 不依赖 tree-sitter / LSP，采用轻量启发式`
- `checks.rs:195-199` — 扫描 `error[` / `error:` / `expected one of` 等子串标记
- `checks.rs:202` — `check_balance` 括号/引号粗略平衡检查

## 影响

- LLM Judge 是设计中的 advisory 证据源，当前完全缺席，`VerificationAgent.deep_verify` 无法获得 LLM 判断
- 语法检查靠子串，无法真正判断语法正确性（合法代码可能含 `error` 字符串，非法代码可能不含任何 marker）

## 修复方案

1. LLM Judge：接入 `Provider`，用 cheap model 对 evidence 做判定，返回 advisory 证据
2. NoSyntaxErrorCheck：依赖 P-01 的 tree-sitter AST，改为 parse 成功即 pass、parse error 即 fail
3. 删除 `Wave 2 B5` / `占位` 字样

## 验收

- LLM Judge 能调用真实 LLM 并返回判定
- NoSyntaxErrorCheck 基于 tree-sitter parse 结果
- 删除占位注释