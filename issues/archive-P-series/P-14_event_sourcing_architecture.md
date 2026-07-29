# P-14: 系统级事件溯源 + Trace + 快照 + 重放架构

> 优先级：P0
> 创建日期：2026-07-27
> 关联：修正 P-02（memory）、P-13（perception）；影响所有 crate
> 状态：架构设计，待评审

## 背景

代码审计发现系统级架构缺陷：当前所有状态（记忆/符号表/CallGraph/任务DAG/swarm 战场/agent 状态机）均为内存 `RwLock<HashMap>`，重启即失。原 P-02/P-13 的修复方案只规划了"状态持久化"，仍未解决以下保障诉求：

- **可恢复**：服务重启后任务从断点继续，而非从零开始
- **可观测**：中间过程节点（ContinuePoint 推进、fuse 触发、tool dispatch、permission 决策、perception 扫描）的发生时机与触发点可查
- **可重放**：通过 log trace 重放任意任务的完整执行过程
- **黑盒测试**：大规模任务跑批后，交叉对比所有 trace，找出项目薄弱链路——不盲目相信单点通过，而是完整交付且各链路符合预期

**根本原则**：状态是结果，**事件序列**才是真相源。当前状态只是事件序列的一个投影。丢了事件序列，就丢了重放能力、丢了时机信息、丢了黑盒测试的基础。

## 设计

### 核心架构

```
┌─ Event Log（append-only，WAL，系统级真相源）──────────────────┐
│  每条事件: id / timestamp / trace_id / span_id /                │
│           parent_span_id / source(触发点) / type / payload      │
│  写入成功后才执行业务逻辑（WAL 语义）                            │
└────────────────────────┬───────────────────────────────────────┘
                         │ 投影
        ┌────────────────┼────────────────┐
        ↓                ↓                ↓
   状态投影层         Trace 层          快照层
  (当前符号表/       (span 树,          (周期性 checkpoint,
   CallGraph/         重放可视化         加速恢复)
   记忆/任务DAG/      和瓶颈分析)
   swarm 战场)
        │
        ↓ 重放
   Replay Engine: 给定 trace_id 或时间范围 → 重建任意时刻状态
        │
        ↓ 黑盒测试
   大规模任务跑批 → 重放所有 trace → 找链路薄弱点
```

### Event Log schema

系统级单表（或按 crate 分表，但 schema 统一）：

```sql
CREATE TABLE events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    timestamp TEXT NOT NULL,          -- ISO 8601, 纳秒精度
    trace_id TEXT NOT NULL,           -- 一次完整任务的 ID（跨 crate 贯穿）
    span_id TEXT NOT NULL,            -- 当前 span ID
    parent_span_id TEXT,              -- 父 span（构成调用树）
    source TEXT NOT NULL,             -- 触发点: startup|watcher|manual|agent_query|agent_loop|swarm|...
    crate TEXT NOT NULL,              -- 产出事件的 crate
    event_type TEXT NOT NULL,         -- 事件类型（见各 crate 事件清单）
    payload TEXT NOT NULL,            -- JSON 序列化的事件特定数据
    seq INTEGER NOT NULL              -- 同 trace_id 内的单调序号
);
CREATE INDEX idx_events_trace ON events(trace_id, seq);
CREATE INDEX idx_events_type ON events(event_type);
CREATE INDEX idx_events_span ON events(span_id);
CREATE INDEX idx_events_time ON events(timestamp);
```

**WAL 语义**：业务逻辑执行前先 append 事件并 fsync，事件写入成功后才更新内存状态。崩溃恢复时 log 尾部可能有"已记录但未执行"的事件——通过 `seq` + 业务 checkpoint 对齐，或用事务（事件 + 状态更新原子提交）。

### 各 crate 事件清单

#### alfred-perception

| event_type | payload | 语义 |
|---|---|---|
| `FileScanned` | `{path, symbols_count, language, triggered_by}` | 文件被扫描，记录触发点 |
| `SymbolResolved` | `{name, locations, query_source}` | 符号查询命中 |
| `CallEdgeDiscovered` | `{caller, callee, path, line}` | 调用边发现 |
| `CacheInvalidated` | `{path, reason}` | AST/符号缓存失效 |
| `FullScanStarted` | `{root, file_count}` | 全量扫描开始 |
| `FullScanCompleted` | `{root, duration_ms, symbols_total}` | 全量扫描完成 |

`triggered_by` 取值：`Startup` / `Watcher` / `Manual` / `AgentQuery` / `IncrementalUpdate`

#### alfred-core/agent_loop

| event_type | payload | 语义 |
|---|---|---|
| `ContinuePointAdvanced` | `{from, to, turn_id}` | 7-continue 状态机推进 |
| `FuseTriggered` | `{fuse_name, reason, action}` | 4 层 fuse 之一触发 |
| `ToolDispatched` | `{tool, input_summary, mode, batch_id}` | 工具调用（串行/并行） |
| `ToolCompleted` | `{tool, duration_ms, is_error, batch_id}` | 工具返回 |
| `VerificationGate` | `{result, evidence_count, reason}` | Done 前验收门 |
| `CompactRun` | `{messages_before, messages_after, anchors_kept}` | compact 投影执行 |
| `ModelSwitched` | `{from_model, to_model, reason}` | 模型切换 |

`source` 取值：`AgentLoop` / `Steer` / `Interrupt` / `FollowUp` / `Continue`

#### alfred-swarm

| event_type | payload | 语义 |
|---|---|---|
| `AgentSpawned` | `{agent_id, role, parent_id, goal_id, depth}` | agent 递归 spawn |
| `AgentStateChanged` | `{agent_id, from, to}` | 状态迁移 |
| `PermissionBridgeRequest` | `{agent_id, tool, request_summary}` | 权限桥接请求 |
| `PermissionBridgeResponse` | `{agent_id, decision, escalated_to}` | 权限决策 |
| `BattlefieldMessage` | `{from, to, kind, size}` | 战场消息 |
| `ResourceLeaseAcquired` | `{agent_id, resource, lease_id}` | 资源锁获取 |
| `ResourceLeaseReleased` | `{lease_id}` | 资源锁释放 |
| `GoalDecomposed` | `{goal_id, subtask_count}` | goal 分解 |
| `SpecCriteriaVerified` | `{goal_id, criterion, passed}` | 验收标准检查 |

#### alfred-memory

> 注：memory 的**数据恢复**由 SQLite 状态表保证（见 P-02，借鉴 metacodes 成熟方案）。本节事件仅用于**可观测/可重放**，不承担数据恢复职责。

| event_type | payload | 语义 |
|---|---|---|
| `MemoryStored` | `{channel, id, content_summary}` | 三通道记忆写入（可观测） |
| `MemoryRecalled` | `{channel, query, hit_count}` | 记忆查询（可观测） |
| `KgUpsert` | `{entity_id, entity_kind, relations_count}` | KG 实体/关系写入（可观测） |
| `TaskCommitted` | `{dag_id, nodes_count}` | TaskDAG 提交（可观测） |
| `TaskUpdated` | `{task_id, from_status, to_status}` | 任务状态变更（可观测） |
| `DistillRun` | `{extracted_count, target_channel}` | 蒸馏执行（可观测） |

#### alfred-server

| event_type | payload | 语义 |
|---|---|---|
| `SessionCreated` | `{session_id, tenant_id}` | 会话创建 |
| `SessionResumed` | `{session_id, turn_id}` | 会话恢复 |
| `GoalAccepted` | `{goal_id, description}` | Goal API 接收 |
| `SseStreamOpened` | `{session_id, client_id}` | SSE 连接 |
| `TenantIsolationChecked` | `{tenant_id, allowed}` | 多租户校验 |

### Trace 层

事件按 `trace_id` 聚合，`span_id`/`parent_span_id` 构成调用树：

```
trace_id=T1 (goal: "实现 X 功能")
├─ span=S1 source=server GoalAccepted
│  ├─ span=S2 source=swarm GoalDecomposed
│  │  ├─ span=S3 source=swarm AgentSpawned (officer-1)
│  │  │  ├─ span=S4 source=agent_loop ContinuePointAdvanced (1→2)
│  │  │  ├─ span=S5 source=agent_loop ToolDispatched (Read)
│  │  │  │  └─ span=S6 source=perception FileScanned (triggered_by=AgentQuery)
│  │  │  ├─ span=S7 source=agent_loop ToolDispatched (Edit)
│  │  │  ├─ span=S8 source=agent_loop VerificationGate (Fail)
│  │  │  └─ span=S9 source=agent_loop ContinuePointAdvanced (→Continue)
│  │  └─ span=S10 source=swarm AgentSpawned (officer-2)
│  └─ span=S11 source=server SseStreamOpened
```

查询能力：
- 按 trace_id 重放完整执行树
- 按 span_type 聚合找瓶颈（"verification 平均耗时 / 触发率"）
- 找异常路径（"第 47 次任务在 ContinuePoint 4→5 之间 fuse 触发，其他任务没有"）

### 快照层

事件 log 无限增长会拖慢恢复，定期 snapshot 当前状态投影：

- `snapshots` 表：`{id, trace_id, timestamp, crate, state_json}`
- 快照频率可配：每 N 事件 / 每 N 分钟 / 每 task 结束 / 每 ContinuePoint
- 恢复时：load 最新 snapshot → replay snapshot 之后的 events → 重建内存状态
- 快照是加速手段，不是真相源——丢了能从 event log 重建

### Replay Engine

核心诉求"通过 log trace 重放过程找薄弱点"的实现：

**输入**：trace_id 集合（一批大规模任务的所有 trace）或时间范围
**输出**：
- 每个任务的完整执行树（可可视化）
- 交叉对比报告
- 链路覆盖率矩阵

**能回答的问题**：
- "第 50 次任务的 perception 扫描比平均慢 10x，因为 Watcher 触发了 3 次 CacheInvalidated"
- "100 次任务中 12 次在 verification gate 失败，其中 8 次是 NoSyntaxError 误报"
- "AgentSpawned 深度达 max_depth=3 的任务有 5 个，其中 3 个超时"
- "PermissionBridgeResponse 中 Escalate 比例 15%，集中在 Write/Edit 工具"
- "CompactRun 后 task_anchors 保留率 100%，无锚丢失"

**黑盒测试流程**：
1. 准备 N 个大规模任务（覆盖不同链路组合）
2. 跑批执行，每个任务一个 trace_id
3. Replay Engine 加载所有 trace
4. 生成链路覆盖率矩阵：哪些 span 类型被覆盖、哪些从未触发
5. 生成异常路径报告：偏离常态的 trace
6. 生成瓶颈报告：耗时/失败率高的 span 类型
7. 人工或自动判定薄弱链路，登记为新 issue

## 实施步骤

### 阶段 1：基础设施

1. 新增 `crates/alfred-trace`（或在 `alfred-infra` 内新增 `trace` 模块）：
   - `EventLog`：SQLite append-only 写入，WAL 模式
   - `Span`：进入/退出自动记录 span（类似 tracing span 但落盘）
   - `TraceCollector`：按 trace_id 聚合
   - `SnapshotStore`：周期性状态快照
2. `Cargo.toml` workspace 加 `rusqlite`（已有）+ `tracing` bridge（把 tracing span 自动桥接到 EventLog）
3. 定义 `Event` 类型（`alfred-proto` 或 `alfred-trace` 内）

### 阶段 2：各 crate 接入

按依赖拓扑：
1. `alfred-core/agent_loop`：ContinuePoint / fuse / tool dispatch / verification gate 事件
2. `alfred-perception`：FileScanned / SymbolResolved / CacheInvalidated 事件（配合 P-13 修正）
3. `alfred-memory`：MemoryStored / KgUpsert / TaskCommitted 事件（配合 P-02 修正）
4. `alfred-swarm`：AgentSpawned / PermissionBridge / Battlefield 事件
5. `alfred-server`：Session / Goal / SSE 事件

每个 crate：在关键操作处 `event_log.append(...)` 先于业务执行，然后更新内存状态。

### 阶段 3：恢复流程

1. 启动时：load 最新 snapshot → replay events → 重建内存状态
2. 未完成的任务（trace 未闭合）：根据最后 span 状态决定 resume 点
3. `session.resume` / `goal.resume` 基于事件 log 恢复到断点

### 阶段 4：Replay Engine + 黑盒测试

1. `alfred-trace` 新增 `ReplayEngine`：
   - `load_trace(trace_id) -> TraceTree`
   - `compare_traces(Vec<trace_id>) -> ComparisonReport`
   - `coverage_matrix(Vec<trace_id>) -> CoverageMatrix`
2. `tests/blackbox/` 新增大规模任务跑批框架：
   - 定义 N 个任务场景
   - 执行并收集 trace
   - 自动生成覆盖率/异常/瓶颈报告

### 阶段 5：快照优化

1. 按配置频率生成 snapshot
2. 恢复时 snapshot + tail events
3. 旧事件归档（可选压缩）

## 验收

### 基础设施
- `EventLog` append-only 写入，WAL 模式，崩溃不丢已提交事件
- `Span` 进入/退出自动记录，支持嵌套
- snapshot 保存/加载 roundtrip 一致

### 各 crate 接入
- agent_loop 的 7 个 ContinuePoint 每次推进都有事件
- perception 每次扫描记录 `triggered_by`
- memory 每次写入有事件
- swarm 每次 agent spawn / permission 决策有事件

### 恢复
- kill -9 后重启，未完成 trace 可从最后 span 恢复
- session.resume 恢复到断点继续
- goal.resume 恢复未完成子任务

### 重放与黑盒测试
- 给定 trace_id 能重建完整执行树
- 100 个任务跑批后能生成覆盖率矩阵
- 能识别异常路径与瓶颈 span
- 能对比"第 N 次任务"与"平均任务"的差异

## 不做清单

- ❌ 用文本日志替代结构化事件 log（文本不可重放）
- ❌ 只存状态不存事件（丢了时机与触发点）
- ❌ 事件 log 与业务执行分离（必须 WAL：先写 log 再执行）
- ❌ 快照作为真相源（快照是加速手段，event log 才是真相源）
- ❌ 各 crate 各自实现事件记录（统一 `alfred-trace` 基础设施）

## 对其他 issue 的影响

- **P-02 修正**：memory 数据恢复由 SQLite 状态表保证（借鉴 metacodes），P-14 事件仅做可观测/可重放
- **P-13 修正**：perception 存储从"状态表"改为"事件 log（可观测）+ 状态投影（恢复）"
- **P-03 修正**：server 多租户/Goal/SSE 事件纳入统一 log
- **P-07 修正**：swarm BaseAgent.run 的事件可观测
- 新增依赖：P-14 是 P-13 修正的前置；P-02 独立（借鉴 metacodes，不依赖 P-14）