# P-03: alfred-server 多租户/Goal API/SSE 流简化

> 优先级：P2
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-03

## 问题

HTTP API 多处简化：多租户隔离形同虚设、session 事件流永远空、Goal API 未接入军团编排。

## 证据

| 端点 | 问题 | 文件:行 |
|---|---|---|
| `DELETE /sessions/:id` | 硬编码 `"default"` tenant，不校验请求方 tenant | `router.rs:87-89` |
| `GET /sessions/:id/events` | 创建无人写入的 channel，永远返回空流 | `router.rs:155-160` |
| `POST /goals` | 用 `EngineHandle.start_run 简化`，未走 GoalCommander + officers | `router.rs:304,310` |
| `POST /sessions/:id/interrupt` | 硬编码 `"default"` tenant | `router.rs:205` |

## 影响

- 多租户隔离失效：任意 tenant 可删除/中断其他 tenant 的 session
- `GET /sessions/:id/events` 功能缺失，客户端无法订阅 session 事件
- Goal API 未接入军团编排，GAP_ANALYSIS 第 48 项标 ✅ 不实

## 修复方案

1. 多租户：从 request header（如 `X-Tenant-Id`）提取 tenant，所有端点统一校验
2. session_events：从 `SessionManager` 获取 session 的 `event_tx` receiver，转 SSE
3. Goal API：接入真实 `GoalCommander` + `BaseAgent`（依赖 P-07 修复）
4. 新增多租户越权测试（tenant A 不能操作 tenant B 的 session）

## 验收

- 越权测试通过
- `GET /sessions/:id/events` 能推送真实事件
- `POST /goals` 能触发 GoalCommander 编排（非空壳）