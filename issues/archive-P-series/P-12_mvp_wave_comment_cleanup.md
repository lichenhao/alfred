# P-12: MVP / Wave 注释清理

> 优先级：P3
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §3

## 问题

用户明确指示"废弃 MVP 版本的设计方案"，但代码仍大量引用 MVP/Wave 2/Wave 3 心智模型。`docs/archive/MVP_SPEC.md` 已归档，`docs/SWARM_DEV_PLAN.md` 的 Wave 切分本质是 MVP 思路换皮，仍在执行轨迹里。

## 证据

| 文件:行 | 残留内容 |
|---|---|
| `crates/alfred-memory/src/lib.rs:1,3,54` | `in-memory MVP` / `Wave 2 B3` / `Wave 3 才加持久化` |
| `crates/alfred-core/src/memory.rs:75` | `Noop 实现（MVP / 精简部署用）` |
| `crates/alfred-core/src/model.rs:65,189` | `TODO: Wave 3 实现` |
| `crates/alfred-perception/src/lib.rs:3` | `Wave 2 B4` |
| `crates/alfred-perception/src/symbols.rs:3` | `Wave 2 范围` / `Wave 3 引入 tree-sitter` |
| `crates/alfred-sandbox/src/patterns.rs:4` | `tree-sitter 集成在 Wave 4 D2` |
| `crates/alfred-verification/src/checks.rs:153` | `Wave 2 B5` |
| `crates/alfred-verification/src/lib.rs:3` | `Wave 2 B5` |

## 影响

- 废弃的设计方案仍在指挥实现心智模型
- 新贡献者读到 `Wave 3` 会误以为有明确后续计划，实际只是推迟标签
- 与"废弃 MVP"指令冲突

## 修复方案

全局替换规则：
- `Wave 2` / `Wave 3` / `Wave 4` / `MVP` → 删除或改为 `TODO: 见 issues/P-XX`
- `简化：` → `TODO(简化): 见 issues/P-XX` 或直接实现
- `占位` / `placeholder` → `TODO(占位): 见 issues/P-XX`

具体映射：
- memory 的 `Wave 3 才加持久化` → `TODO: 见 issues/P-02`
- model.rs 的 `Wave 3 实现` → `TODO: 见 issues/P-05`
- perception 的 `Wave 3 引入 tree-sitter` → `TODO: 见 issues/P-01`
- sandbox 的 `Wave 4 D2` → `TODO: 见 issues/P-04`

同时建议评估 `docs/SWARM_DEV_PLAN.md` 是否归档（其 Wave 切分是 MVP 换皮）。

## 验收

- `grep -ri "wave\|mvp" crates/` 无结果（或全部指向 issue 编号）
- `docs/SWARM_DEV_PLAN.md` 归档或标注"历史规划，不再作为实现依据"