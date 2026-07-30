# P-07: alfred-swarm/agent.rs BaseAgent.run 空壳

> 优先级：P1
> 创建日期：2026-07-27
> 审计来源：AUDIT_2026-07-27 §2 P-07

## 问题

`BaseAgent::run` 不执行任何实际工作，直接返回成功。`handle_permission_request` 靠工具名子串匹配。

## 证据

- `crates/alfred-swarm/src/agent.rs:177` — `简化：等待取消或立即完成` → `run()` 直接 `set_state(Done)` 返回成功
- `agent.rs:184-191` — `artifacts: vec![]`, `evidence: vec![]`, `summary: "agent {} completed"` 模板字符串
- `agent.rs:199` — `简化：officer/commander 默认允许 read，其他 escalate` → 用 `tool_name.contains("Read")` 判定

## 影响

- BaseAgent 是军团编排基础执行单元，`run()` 空壳意味着 Goal API 即便接入 GoalCommander（P-03），officer 也不会真正执行任务
- 权限桥接靠子串匹配，`ReadFile` 会误判为 read，`WriteRead` 会误放行

## 修复方案

1. `BaseAgent::run` 应真正调用 `caps` 里的 AgentLoop 或至少执行 `tools` 完成一个最小任务
2. 若 BaseAgent 定位是测试桩，应移到 `test_support.rs` 并明确标注 `TestAgent`
3. `handle_permission_request` 改为基于 `tool.is_read_only` 属性判定，而非子串
4. 生产用 Agent 应有真实实现（如 `LoopAgent` 包装 AgentLoop）

## 验收

- 生产 Agent 能执行真实任务并产出 evidence
- 权限判定基于 tool 属性而非字符串
- 测试桩与生产实现分离