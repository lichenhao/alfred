# G-15: 多 session 并发 + 租户隔离实现不完整

> 优先级：P1（安全问题）
> 创建日期：2026-07-29
> 关联：P-03（server 多租户简化）；CLAUDE.md §2.4

## 问题

Server 模式的多 session 并发和租户隔离存在多个安全漏洞（P-03 已覆盖部分，本 issue 补充未覆盖的 gap）：

1. **tenant_id 提取方式不一致**：部分端点从 header 提取，部分从 body 提取，部分硬编码 "default"
2. **session_events 硬编码 "default" tenant**：任何 tenant 可订阅其他 tenant 的 session 事件
3. **无 session 所有权校验**：DELETE/interrupt/steer 等操作不校验 session 属于哪个 tenant
4. **无并发 session 数量限制**：一个 tenant 可创建无限 session 耗尽资源

## 证据

### tenant_id 提取不一致

`crates/alfred-server/src/router.rs`：
- `POST /sessions` — 从 body 提取 tenant_id
- `DELETE /sessions/:id` — 硬编码 `"default"` (L87-89)
- `POST /sessions/:id/interrupt` — 硬编码 `"default"` (L205)
- `GET /sessions/:id/events` — 硬编码 `"default"` (L155-160)

### session_events 无 tenant 校验

```rust
// router.rs:155-160
async fn session_events(/* ... */) {
    let tenant = "default";  // ← 硬编码
    // 任何 tenant 可订阅任何 session 的事件
}
```

### 无 session 所有权校验

```rust
// router.rs:87-89
async fn delete_session(/* ... */) {
    let tenant = "default";  // ← 不校验 session 属于哪个 tenant
    session_mgr.delete(&session_id).await;
}
```

### 无并发 session 限制

`SessionManager` 无 `max_sessions_per_tenant` 配置——一个 tenant 可无限创建 session。

## 与参考产品对照

- **claude-code**：单用户 CLI，无多租户需求
- **pi**：有 `SessionTree` + parentId 树结构，session 有明确的 ownership
- **metacodes**：有 session 级权限隔离

## 影响

- **跨租户数据泄露**：tenant A 可订阅 tenant B 的 session 事件
- **跨租户操作**：tenant A 可删除/中断 tenant B 的 session
- **资源耗尽**：一个 tenant 可创建无限 session

## 修复方案

1. **统一 tenant_id 提取**：所有端点从 `X-Tenant-Id` header 提取
2. **Session 所有权校验**：所有 session 操作校验 `session.tenant_id == request.tenant_id`
3. **session_events tenant 校验**：订阅事件前校验 session 所有权
4. **并发 session 限制**：`SessionManager` 新增 `max_sessions_per_tenant`（默认 10）
5. **session 创建审计**：记录 tenant/session 创建/删除日志

## 验收

- tenant A 创建的 session，tenant B 无法 DELETE/interrupt/steer/events
- `X-Tenant-Id` header 缺失时返回 `400 Bad Request`
- 超过 `max_sessions_per_tenant` 时返回 `429 Too Many Sessions`
- 黑盒测试：两个 tenant 并发创建 session，互不干扰