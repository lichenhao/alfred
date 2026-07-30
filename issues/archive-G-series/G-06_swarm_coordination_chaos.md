# G-06: Swarm 协同作战能力缺失 — 群战变混战

> 优先级：P1（核心设计能力未实现）
> 创建日期：2026-07-29
> 关联：P-07（BaseAgent.run 空壳）

## 问题

alfred-swarm 的架构设计（Commander/Officer/Soldier 分层 + 三种编排策略 + 共享战场 + 租约）看似完整，但实现层面存在多个致命缺陷，导致多 agent 协同实际上是"混战"而非"群战"：

1. **decompose_goal 是字符串分割**：不调用 LLM，分解结果内容被丢弃
2. **Hierarchical 策略无层级递归**：Officer 不会分解任务给 Soldier
3. **无任务 DAG 和依赖管理**：任务间依赖关系完全忽略
4. **验收逻辑形同虚设**：`|| all_success` 短路使 criteria 失效
5. **资源锁无死锁检测**：`try_acquire` 失败直接放弃，无等待队列
6. **无 agent 间知识共享**：消息板是简单 Vec，无结构化知识传递

## 证据

### decompose_goal 是字符串分割 (commander.rs:300-318)

```rust
async fn decompose_goal(&self, goal: &str) -> Result<Vec<SubGoal>, SwarmError> {
    let parts: Vec<&str> = goal.split(';').collect();  // ← 按 ';' 分割
    let sub_goals = parts.iter().map(|p| SubGoal {
        description: p.trim().to_string(),
        // ...
    }).collect();
    Ok(sub_goals)
}
```
- 不调用 LLM 进行目标分解
- 分解结果 `_desc` 变量名（L313）— 描述内容被丢弃

### Hierarchical 无层级递归 (commander.rs:168-208)

```rust
async fn dispatch_hierarchical(&self, sub_goals, officers) {
    for (i, sg) in sub_goals.iter().enumerate() {
        let officer = &officers[i % officers.len()];
        let outcome = officer.run(/* ... */).await;  // ← 串行，无递归
        // Officer 不会进一步分解任务给 Soldier
    }
}
```
- 名为"分层"实为"轮询串行"
- Officer.run 直接执行，不创建 Soldier 子任务

### 无任务 DAG

`battlefield.rs` 注释声称"任务 DAG"但无任何 DAG 数据结构：
- 无 `TaskDag` 结构体
- 无 `task_dependencies` 字段
- 无拓扑排序或 frontier 计算
- `SubGoal` 无 `depends_on` 字段

对比：`alfred-memory` 有完整的 DAG 实现（`task_commit_dag`/`task_frontier`/`task_update`），但 swarm 未使用。

### 验收逻辑短路 (commander.rs:131-136)

```rust
let all_success = outcomes.iter().all(|o| o.success);
let criteria_met = self.check_criteria(goal, &artifacts) || all_success;
// ↑ || all_success 使 criteria 检查可被绕过
```
- 即使 `check_criteria` 返回 false，只要所有 agent 报告 success（而 BaseAgent 永远返回 true），验收就通过

### 资源锁无死锁检测 (battlefield.rs:113-130)

```rust
async fn try_acquire(&self, resource: ResourceId, agent: AgentId) -> bool {
    self.resource_locks.entry(resource)
        .or_insert_with(|| agent)
        .value() == &agent  // ← 已被他人持有直接返回 false
}
```
- 无等待队列
- 无超时释放
- 无死锁检测

### 事件流不完整

| 事件 | 发送位置 | 状态 |
|------|---------|------|
| `SwarmEvent::TaskAssigned` | dispatch_* | ✅ 发送 |
| `SwarmEvent::TaskCompleted` | dispatch_hierarchical/peer | ✅ 发送 |
| `SwarmEvent::TaskCompleted` | dispatch_centralized | ❌ 缺失 |
| `SwarmEvent::GoalStarted` | execute | ❌ 缺失 |
| `SwarmEvent::GoalCompleted` | execute | ❌ 缺失 |

## 与参考产品对照

- **claude-code**：`Agent` 工具 spawn subagent，有明确的 task ownership 和独立 context，subagent 结果通过 `TaskOutput` 返回
- **pi**：`splitDeferredTools` 按工具依赖分流，有 `addedToolNames` 工具自扩展机制
- **metacodes**：`Task` 工具有完整的 Create/Get/List/Update/Stop 状态机
- **alfred 自身**：`alfred-memory` 有完整的 DAG 实现（`task_commit_dag`/`task_frontier`），但 swarm 完全未复用

## 影响

- **Goal 分解无智能**：按 `;` 分割字符串，无法处理复杂目标
- **任务间无依赖管理**：并行任务可能互相冲突，串行任务无顺序保证
- **验收形同虚设**：BaseAgent 永远 `success: true`，验收自动通过
- **资源竞争无仲裁**：多 agent 同时写同一文件会冲突
- **群战=混战**：无精细化分工、无依赖编排、无冲突避免

## 修复方案

1. **decompose_goal 接入 LLM**：通过 `caps` 调用 LLM 进行智能目标分解，生成有依赖关系的 SubGoal 树
2. **复用 alfred-memory 的 DAG**：`SubGoal` 增加 `depends_on` 字段，使用 `task_commit_dag`/`task_frontier` 管理执行顺序
3. **Hierarchical 实现真正递归**：Officer 收到 SubGoal 后可进一步分解给 Soldier
4. **修复验收逻辑**：删除 `|| all_success`，criteria 检查必须独立通过
5. **资源锁增加等待队列**：`try_acquire` 失败时加入等待队列，支持超时释放和死锁检测
6. **补全事件流**：增加 `GoalStarted`/`GoalCompleted`/`TaskCompleted`（centralized）
7. **结构化知识传递**：消息板支持结构化 Artifact 传递（代码片段、文件路径、决策记录）

## 验收

- `decompose_goal("build and test; deploy to staging")` 生成两个有依赖关系的 SubGoal
- Officer 能将 SubGoal 进一步分解给 Soldier
- 并行 agent 写同一文件时，资源锁排队等待
- 验收逻辑 `check_criteria` 返回 false 时，即使所有 agent success=true，Goal 也不通过
- 事件流包含 `GoalStarted → TaskAssigned → TaskCompleted → GoalCompleted`