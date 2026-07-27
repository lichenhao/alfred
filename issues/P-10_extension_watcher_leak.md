# P-10: alfred-extensions/loader.rs watcher 泄漏

> 优先级：P3
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-10

## 问题

热加载的 notify watcher 用 `std::mem::forget` 泄漏以保持运行；Remove 事件全量重扫。

## 证据

- `crates/alfred-extensions/src/loader.rs:232-234` — `简化：泄漏 watcher 以保持运行` + `std::mem::forget(watcher)`
- `crates/alfred-extensions/src/loader.rs:220` — `简化：全量重扫`（Remove 事件）

## 影响

- 每次调用 `start_hot_reload` 都泄漏一个 watcher，长期运行内存增长
- Remove 事件全量重扫效率低
- GAP_ANALYSIS 第 44 项"热加载/卸载 ✅"未提及此缺陷

## 修复方案

1. watcher 保存到 `watch_handles`（已有字段）而非 `forget`
2. 提供 `stop_hot_reload` 方法 drop watcher
3. Remove 事件改为只移除对应插件（路径匹配），不全量重扫

## 验收

- 多次 start/stop 无内存增长
- Remove 事件只移除对应插件