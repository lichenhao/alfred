# P-06: alfred-infra/net.rs H2/H3 协议未实现

> 优先级：P2
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-06

## 问题

`ProtocolPreference` 配置存在但所有分支都走 `fetch_h1`（reqwest）。workspace 有 `quinn`/`h3`/`h3-quinn` 依赖但未使用。

## 证据

- `crates/alfred-infra/src/net.rs:197` — `PreferH3 => self.fetch_h1(&req).await, // TODO: H3 降级`
- `crates/alfred-infra/src/net.rs:198` — `H2Only => self.fetch_h1(&req).await, // TODO: H2`
- `net.rs:210` — 返回的 `protocol` 字段硬编码 `"h1.1"`

## 影响

协议偏好配置是空开关，用户配置 H3/H2 实际仍走 H1。性能与设计承诺不符。

## 修复方案

1. 实现 `fetch_h3`：用 `quinn` + `h3-quinn` 建立 H3 连接
2. 实现 `fetch_h2`：用 `hyper` 的 H2 支持
3. `PreferH3`：先尝试 H3，失败降级 H2，再降级 H1
4. `protocol` 字段返回真实协议
5. 若暂不实现，应在 `ProtocolPreference` 文档标注 `H3/H2 暂降级 H1`，避免误导配置

## 验收

- H3 端点能走 H3
- 降级链路正确（H3 失败 → H2 → H1）
- 删除 `TODO` 注释