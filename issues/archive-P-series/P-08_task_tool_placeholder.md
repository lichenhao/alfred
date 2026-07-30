# P-08: alfred-tools/exec.rs Task 工具 placeholder

> 优先级：P3
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-08

## 问题

Task 工具 `list` 动作返回占位字符串，不查询真实任务状态。

## 证据

- `crates/alfred-tools/src/exec.rs:239` — `"list" => "tasks listed (placeholder)".to_string()`
- `crates/alfred-tools/src/exec.rs:61` — `解析命令为 CommandSpec（简化：用 sh -c）`

## 影响

GAP_ANALYSIS 第 33 项"15 个内置工具 ✅"判定失真——Task 工具的 list 动作不工作。

## 修复方案

1. Task 工具接入 `MemoryEngine` 的 TaskDAG（`task_frontier` / `task_update`）
2. `list` 动作查询当前 session 的任务列表
3. `create`/`update`/`get` 动作写入/读取 TaskDAG
4. 删除 `placeholder` 字样

## 验收

- `list` 返回真实任务列表
- `create` 后 `list` 能查到
- 删除 `placeholder`