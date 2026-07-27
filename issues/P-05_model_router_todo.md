# P-05: alfred-core/model.rs ModelRouter 关键能力 TODO

> 优先级：P2
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-05

## 问题

`ModelCatalog::refresh_from_provider` 和 `ComplexityAssessor::LlmPrejudge` 都是空实现，注释标注 `TODO: Wave 3`。

## 证据

- `crates/alfred-core/src/model.rs:65` — `refresh_from_provider` 直接 `Ok(())`，注释 `TODO: Wave 3 实现（调用 provider.models() 并合并）`
- `crates/alfred-core/src/model.rs:189` — `LlmPrejudge` 分支直接返回 `Complexity::Moderate`，注释 `TODO: Wave 3 实现（额外 1 次 cheap LLM call）`

## 影响

- 模型动态发现缺失：catalog 只能靠配置静态注入
- LLM 预判复杂度缺失：配置了 `LlmPrejudge` 策略的调用方得到的是恒定 `Moderate`，等于策略不生效
- trait 接口已暴露，调用方无法区分"真实现"与"空操作"

## 修复方案

1. `refresh_from_provider`：调用 `Provider::models()`（trait 方法需补），合并去重后写入 catalog
2. `LlmPrejudge`：用 cheap model 做一次单次调用判定复杂度，返回真实结果
3. 两个方法若暂不实现，应在 trait 文档明确标注 `unimplemented` 并返回 `Err`，而非静默 `Ok`

## 验收

- `refresh_from_provider` 能从 Anthropic provider 拉取模型列表
- `LlmPrejudge` 能返回非恒定结果
- 删除 `Wave 3` 字样