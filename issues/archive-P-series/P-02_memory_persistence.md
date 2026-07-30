# P-02: alfred-memory 持久化与恢复（借鉴参考项目成熟方案）

> 优先级：P1
> 创建日期：2026-07-27
> 修订：2026-07-27 — 删除自研事件溯源设计，改为借鉴 metacodes/pi 成熟方案
> 关联：P-14（事件溯源架构）、P-12（MVP 注释清理）
> 状态：设计提案，待评审

## 背景

`alfred-memory` 全部用 `RwLock<HashMap>` 实现，进程退出即丢失。`ARCHITECTURE.md §10.1` 明确要求"存储：sqlite + hnswlib"，但代码自述为 "in-memory MVP"（P-12 待清理）。

**修订说明**：初版 P-02 和 P-14 提出自研事件溯源架构。经审视，记忆/恢复不应自研——参考项目 metacodes 和 pi 已有成熟落盘/恢复方案，直接借鉴。

## 参考项目成熟方案

### metacodes：bincode + suspend.json 分层落盘

来源：`docs/reference-extract/metacodes-extract.md §2`

**两层持久化**：

1. **SessionStore**：每 turn checkpoint，session conversation 用 bincode 序列化落盘
   - 路径：`~/.alfred/sessions/{session_id}/conversation.bincode`
   - 时机：每 turn 结束（非每条消息）
   - 格式：bincode（二进制，紧凑高效）

2. **suspend.json**：挂起时（权限询问/Ctrl+B）写 `SuspendInfo`
   - 路径：`~/.alfred/sessions/{session_id}/suspend.json`
   - schema：
     ```zig
     SuspendInfo {
       session_id, turn, timestamp,
       pending_request: { tool_use_id, kind, payload_json },
       partial_state: pending_permission | pending_tool | pending_stream | pending_subagent,
       completed_results: ?[][]const u8,  // 同 turn 已完成的 tool_result stash
     }
     ```
   - 恢复后立即删除

**恢复流程**（`resumeRun(session_id)`）：
1. 读 suspend.json
2. 若不存在 → 从 SessionStore 加载完整 session（正常恢复）
3. 若存在 → 按 `partial_state` 分场景恢复（权限/tool/stream/subagent）
4. 恢复成功后删除 suspend.json

**关键设计**：`completed_results` stash——同 turn 内多个 tool_use 部分完成时，挂起前把已完成的 tool_result stash，恢复时重新注入，避免重复执行。

### pi：JSONL 顺序追加 + SessionTree

来源：`docs/reference-extract/pi-extract.md §4`

**持久化格式**：JSONL 顺序追加，每个 session 一个 `.jsonl` 文件
```
~/.alfred/sessions/{session_id}.jsonl
{"role":"user","content":"...","timestamp":...}
{"role":"assistant","content":"...","timestamp":...}
```

**特点**：
- 追加写入（append-only），崩溃不丢已写入消息
- `parentId` 构成 session 树，支持 fork（整文件拷贝）
- `switchSession(id)` 加载 JSONL → 发射 `session_start { reason: "resume" }`

### metacodes KG：sqlite 持久化

来源：`docs/reference-extract/metacodes-extract.md §8`

- `KgRecall` / `KgRemember` 工具直接操作 sqlite + hnswlib
- KG 独立于 session conversation，跨会话累积
- `taskFrontier(dag_id)` 从 KG 查询任务 DAG

## alfred 采纳方案

**借鉴 metacodes 的 bincode + suspend.json 分层方案**（已与 ARCHITECTURE.md §19 对齐），**补充 sqlite KG 持久化**（§10.1 已要求）：

### 1. SessionStore（借鉴 metacodes）

- **格式**：bincode 序列化（workspace 已有 `bincode` 依赖）
- **路径**：`~/.alfred/sessions/{session_id}/conversation.bincode`
- **时机**：每 turn checkpoint（`inter_turn_gap` ContinuePoint 1）
- **内容**：`SerializableSession`（已有中间类型，见 `alfred-core/src/session.rs`）

现状：`SqliteSessionStore` 已实现 save/load（`alfred-infra/src/session_store.rs`），但用 SQLite 而非 bincode 文件。**保留现有 SQLite 实现作为 SessionStore**——SQLite 比 bincode 文件更易查询（`list`/`filter`），且已通过 3 个 roundtrip 测试。metacodes 用 bincode 是 Zig 生态选择，alfred Rust 生态 SQLite 更自然。

### 2. suspend.json（借鉴 metacodes，已与 §19 对齐）

ARCHITECTURE.md §19.1 已定义完整 `SuspendInfo` schema 和分场景恢复策略，**代码未实现**。本 issue 范围：确保 memory 恢复与 session 恢复协调。

- `SuspendInfo` 落盘时，memory 引擎应 flush 未持久化的 auto_mem/KG 变更到 SQLite
- `resumeRun` 时，memory 引擎从 SQLite load，与 session 恢复同步
- memory 不独立做 suspend/resume——跟随 session 生命周期

### 3. KG 持久化（借鉴 metacodes，ARCHITECTURE.md §10.1 已要求）

`ARCHITECTURE.md §10.1` 明确：**存储：sqlite + hnswlib**。当前是 `RwLock<HashMap>`。

- **SQLite 表**（三通道各自建表）：
  ```sql
  -- 通道 B：自管记忆
  CREATE TABLE auto_mem (
      id TEXT PRIMARY KEY,
      kind TEXT NOT NULL,
      content TEXT NOT NULL,
      source_session TEXT NOT NULL,
      confidence REAL NOT NULL,
      created_at TEXT NOT NULL
  );

  -- 通道 C：图记忆
  CREATE TABLE kg_entities (
      id TEXT PRIMARY KEY,
      kind TEXT NOT NULL,
      content TEXT NOT NULL,
      metadata TEXT NOT NULL,
      created_at TEXT NOT NULL,
      hit_count INTEGER DEFAULT 0
  );
  CREATE TABLE kg_relations (
      from_id TEXT NOT NULL,
      to_id TEXT NOT NULL,
      kind TEXT NOT NULL,
      PRIMARY KEY (from_id, to_id, kind)
  );

  -- 任务 DAG
  CREATE TABLE dags (
      dag_id TEXT PRIMARY KEY,
      root_task_id TEXT NOT NULL,
      nodes TEXT NOT NULL,  -- JSON 序列化 Vec<TaskNode>
      step_texts TEXT NOT NULL
  );
  CREATE TABLE task_index (
      task_id TEXT PRIMARY KEY,
      dag_id TEXT NOT NULL,
      step_index INTEGER NOT NULL
  );
  ```
- **hnswlib**：用于 `kg_scoped_recall` 的向量相似度检索（BM25 + 向量混合）。首版可只用 SQLite FTS5 全文检索，hnswlib 作为后续增强。
- **WAL 模式**：SQLite 开启 WAL，写入先落盘再返回（借鉴 metacodes 每 turn checkpoint 语义）

### 4. InMemoryMemoryEngine 保留为测试用

- 删除 `MVP` / `Wave 3` 注释（P-12）
- `AlfredBuilder` 默认装配 `SqliteMemoryEngine`，`InMemoryMemoryEngine` 需显式选择
- 测试中用 `InMemoryMemoryEngine` 避免文件 IO

### 5. 与 P-14 事件溯源的关系

P-14 的 `events` 表记录 memory 操作事件（`MemoryStored`/`KgUpsert`/`TaskCommitted`），但这些事件是**可观测/可重放**用途，不是**数据恢复**用途。数据恢复由 SQLite 状态表保证。两者关系：

- **恢复**：SQLite 状态表（本 issue）→ 重启 load → 内存索引
- **可观测/重放**：P-14 事件 log → trace 重放 → 黑盒测试

P-14 事件 log 不负责数据恢复，避免与 SQLite 状态表职责重叠。

## 修复步骤

1. 新建 `SqliteMemoryEngine`（`crates/alfred-memory/src/sqlite.rs`）：
   - 实现 `MemoryEngine` trait
   - 三通道 + TaskDAG 各自 SQLite 表
   - WAL 模式
   - `kg_scoped_recall` 首版用 SQLite FTS5，hnswlib 后续
2. `InMemoryMemoryEngine` 保留，删除 `MVP`/`Wave 3` 注释
3. `AlfredBuilder` 默认装配 `SqliteMemoryEngine`
4. 配合 §19 session 恢复：`SuspendInfo` 落盘前 flush memory，`resumeRun` 时 load memory
5. 测试：
   - 现有 13 个记忆测试的等价 SQLite 版
   - 进程重启后记忆可恢复 roundtrip
   - KG 查询一致性（store → kill → load → query）

## 验收

- `SqliteMemoryEngine` 通过现有 13 个记忆测试的等价版
- 进程重启后 KG/auto_mem/TaskDAG 可恢复
- `cargo test -p alfred-memory` 全绿
- 代码中无 `MVP` / `Wave` 字样
- memory 恢复与 session 恢复（§19）协调一致

## 不做清单

- ❌ 自研事件溯源做数据恢复（用 SQLite 状态表，借鉴 metacodes）
- ❌ memory 独立做 suspend/resume（跟随 session 生命周期）
- ❌ 首版引入 hnswlib（先用 SQLite FTS5，hnswlib 后续增强）
- ❌ P-14 事件 log 承担数据恢复职责（只做可观测/重放）