# G-19: 知识图谱化协同关系缺失 — Agent 协同无结构化建模

> 优先级：P2（架构能力缺失）
> 创建日期：2026-07-29
> 关联：G-06（swarm 协同混战）；G-14（KG 未接入）

## 问题

用户明确要求"agent 协同关系的知识图谱化"和"swarm 协同作战的精细化管理"。当前项目虽然 `alfred-memory` 有知识图谱实现，但：

1. **Agent 协同关系未建模为知识图谱**：agent 间的依赖、通信、产物传递无结构化表示
2. **无协同关系可视化**：无法导出 agent 协同关系的 DOT 图谱
3. **无协同历史检索**：无法查询"agent A 和 agent B 之前协作过哪些任务"
4. **swarm 战场与知识图谱未桥接**：`battlefield.rs` 的消息板/产物仓库与 `alfred-memory` 的 KG 完全独立

## 证据

### Agent 协同关系无 KG 建模

`crates/alfred-swarm/src/battlefield.rs` — 共享战场仅用 `RwLock<Vec<SharedMessage>>` 和 `RwLock<HashMap<ArtifactId, Artifact>>`：
- 无 `kg_upsert` 调用
- 无 agent 关系实体（如 `AgentA DependsOn AgentB`）
- 无任务分配关系实体

`crates/alfred-memory/src/lib.rs` — KG 支持 6 种关系（DependsOn/Calls/Implements/Contradicts/Supersedes/PartOf），但 swarm 未使用。

### 无协同可视化

`alfred-memory` 有 `export_dag` 生成 DOT，但仅用于任务 DAG，不包含 agent 协同关系。

### 无协同历史

`recall_auto` 和 `kg_scoped_recall` 可检索记忆，但 swarm 不调用这些方法记录协同历史。

## 与参考产品对照

- **metacodes**：有 `KgRecall`/`KgRemember` 工具，LLM 可主动检索和存储知识图谱中的关系
- **claude-code**：`Agent` 工具 spawn subagent 有明确 ownership 和 task context，结果通过 `TaskOutput` 返回——结构化的 agent 协同
- **pi**：`SessionTree` 有 parentId 树结构，session 间 fork/merge 有明确关系

## 影响

- **协同关系不可追溯**：无法查询 agent 间的协作历史
- **无协同优化**：无法基于历史协同关系优化任务分配
- **无冲突预测**：无法基于 KG 关系预测哪些 agent 可能冲突
- **无可视化**：无法展示 agent 协同图谱

## 修复方案

1. **Agent 协同关系 KG 建模**：
   - 新增 KG 实体类型：`Agent`、`Task`、`Artifact`、`Decision`
   - 新增 KG 关系类型：`AssignedTo`、`ProducedBy`、`ReviewedBy`、`BlockedBy`、`CollaboratedWith`
   - swarm dispatch 时 `kg_upsert` 记录分配关系
   - agent 完成时 `kg_upsert` 记录产物关系
2. **战场与 KG 桥接**：
   - `battlefield.rs` 的 `post_message` → 同时 `kg_upsert` 记录通信关系
   - `artifact_store` → 同时 `kg_upsert` 记录产物关系
   - `resource_lock` → 同时 `kg_upsert` 记录资源依赖关系
3. **协同可视化**：
   - `export_swarm_graph` — 导出 agent 协同关系 DOT 图
   - 包含 agent 节点、任务节点、产物节点、关系边
4. **协同历史检索**：
   - `kg_query("agent A collaborated with agent B")` → 返回协作过的任务列表
   - `kg_query("agent A blocked by agent B")` → 返回阻塞历史
5. **协同优化**：
   - 基于历史协同关系推荐任务分配
   - 基于冲突历史避免冲突组合

## 验收

- swarm dispatch 后 KG 中有 `Agent AssignedTo Task` 关系
- agent 完成后 KG 中有 `Artifact ProducedBy Agent` 关系
- `export_swarm_graph` 生成包含所有 agent/任务/产物/关系的 DOT 图
- `kg_query` 能检索 agent 协同历史
- 黑盒测试：多 agent 协同后，KG 中有完整的关系图谱