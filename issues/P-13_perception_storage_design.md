# P-13: perception 存储分层设计（事件溯源 + AST 缓存 + 投影 + 内存索引）

> 优先级：P1
> 创建日期：2026-07-27
> 修订：2026-07-27 — 从"状态表持久化"改为"事件溯源 + 状态投影"，纳入 P-14 系统级架构
> 关联：P-01（perception tree-sitter 改造）、P-14（事件溯源架构）
> 状态：设计提案，待评审

## 背景

P-01 规划引入 tree-sitter 并提取符号/边。随之而来的问题：提取出的结构感知数据（符号、调用边、依赖边、AST 树）应该存哪里、怎么查询、怎么恢复？

**初版 P-13** 围绕查询速度优化，设计了 SQLite 三张状态表（`symbols`/`call_edges`/`dep_edges`）+ 内存索引。审计发现根本性盲区：只存当前状态快照，丢失了中间过程节点的发生时机与触发点，破坏可恢复/可观测/可重放保障。

**本版修正**：纳入 P-14 事件溯源架构。事件 log 是真相源，状态表降级为投影，内存是投影的缓存。每次扫描/查询产出事件并先落盘（WAL），再更新内存。

## 设计判断

### "AST 入 KG" 仍是结构错配

AST 是按文件的层次树（parent/children），KG 是跨文件的关系图（实体+边）。把树结构塞进图数据库会退化成递归图遍历，比直接遍历树慢一个数量级，且存储膨胀、更新复杂。

agent 检索代码时真正需要的**不是 AST 节点本身，而是从 AST 提取出的符号与关系边**：

| 查询模式 | 数据形态 | 正确存储 |
|---|---|---|
| `definition of X` | name → location 倒排 | 符号投影（HashMap / SQLite 索引） |
| `references to X` | name → locations 倒排 | 符号投影 + 正文扫描 |
| `callers of X` / `callees of X` | 图边遍历 | CallEdge 投影邻接表 |
| `AST of file F` | 单文件树 | LRU 缓存（按需重 parse） |
| `functions taking type T` | 跨切面 | 符号投影过滤 + 类型解析 |

### 状态 vs 事件：真相源是事件序列

| 诉求 | 只存状态（初版 P-13） | 事件溯源（本版） |
|---|---|---|
| 当前符号表 | ✅ 有 | ✅ 有（投影） |
| 何时扫描的 | ❌ 丢 | ✅ 事件 timestamp |
| 触发点 | ❌ 丢 | ✅ 事件 `source`/`triggered_by` |
| 过程重放 | ❌ 不能 | ✅ replay events |
| 大规模任务薄弱点 | ❌ 不能 | ✅ trace 交叉对比 |
| 崩溃恢复 | ⚠️ 只恢复状态 | ✅ 恢复状态 + 未完成任务断点 |

## 分层存储方案

```
tree-sitter parse（按需 / 增量，文件变更触发）
        │
        ↓ 提取
Symbol + CallEdge + DepEdge 事实
        │
        ↓ 产出事件（WAL：先落盘）
┌─ Event Log（append-only，真相源，见 P-14）──────────────────┐
│  FileScanned { path, symbols, triggered_by, timestamp }     │
│  CallEdgeDiscovered { caller, callee, path }                │
│  CacheInvalidated { path, reason }                          │
│  SymbolResolved { name, locations, query_source }           │
└────────────────────────┬────────────────────────────────────┘
                         │ 投影
        ┌────────────────┼────────────────┐
        ↓                ↓                ↓
   状态投影层         快照层            AST 缓存
  (symbols 表 /      (周期性           (LruCache<PathBuf, Tree>,
   call_edges 表 /    checkpoint)       不入库)
   dep_edges 表)
        │
        ↓ 启动 load + 增量维护
   内存索引（查询热路径）
   HashMap<name, Vec<Symbol>>
   HashMap<caller, Vec<CallEdge>>
   ...
```

### 层 1：Event Log（真相源，见 P-14）

perception 事件纳入 P-14 统一 `events` 表，`crate = "alfred-perception"`：

| event_type | payload 关键字段 | 语义 |
|---|---|---|
| `FileScanned` | `path, symbols_count, language, triggered_by` | 文件扫描，记录触发点 |
| `SymbolResolved` | `name, locations, query_source` | 符号查询命中 |
| `CallEdgeDiscovered` | `caller, callee, path, line` | 调用边发现 |
| `CacheInvalidated` | `path, reason` | AST/符号缓存失效 |
| `FullScanStarted` | `root, file_count` | 全量扫描开始 |
| `FullScanCompleted` | `root, duration_ms, symbols_total` | 全量扫描完成 |

`triggered_by`：`Startup` / `Watcher` / `Manual` / `AgentQuery` / `IncrementalUpdate`

**WAL 语义**：扫描/查询操作先 append 事件到 log 并确认落盘，再更新内存索引。崩溃时 log 尾部"已记录未执行"事件通过 `seq` + checkpoint 对齐。

### 层 2：状态投影（SQLite，可从事件重建）

三张表从"真相源"降级为"投影"，丢了能从 event log 重建：

```sql
CREATE TABLE symbols (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    line INTEGER NOT NULL,
    column INTEGER NOT NULL,
    language TEXT NOT NULL
);
CREATE INDEX idx_symbols_name ON symbols(name);
CREATE INDEX idx_symbols_path ON symbols(path);

CREATE TABLE call_edges (
    id INTEGER PRIMARY KEY,
    caller TEXT NOT NULL,
    callee TEXT NOT NULL,
    caller_path TEXT NOT NULL,
    callee_path TEXT,
    line INTEGER NOT NULL
);
CREATE INDEX idx_call_edges_caller ON call_edges(caller);
CREATE INDEX idx_call_edges_callee ON call_edges(callee);

CREATE TABLE dep_edges (
    id INTEGER PRIMARY KEY,
    source TEXT NOT NULL,
    target TEXT NOT NULL,
    kind TEXT NOT NULL
);
CREATE INDEX idx_dep_edges_source ON dep_edges(source);
```

- **冷启动**：load 最新 snapshot → replay snapshot 后的 events → 重建投影 → load 进内存
- **增量更新**：文件变更 → append `CacheInvalidated` + `FileScanned` 事件 → `DELETE FROM symbols WHERE path=?` → `INSERT` 新符号 → 更新内存
- **投影丢失可恢复**：`rebuild_projections(trace_id_range)` 从事件重放重建任意时间范围的状态

### 层 3：AST 缓存（不入库）

- `LruCache<PathBuf, tree_sitter::Tree>`，容量默认 64 文件
- 未命中时 tree-sitter parse（几毫秒）
- 文件变更 → append `CacheInvalidated` 事件 → 失效该路径缓存
- `ast(path)` 查询返回缓存树或触发 parse
- AST 是中间产物，不持久化

### 层 4：内存索引（查询热路径，投影的缓存）

启动时从投影 load，运行时随事件增量维护：

```rust
struct PerceptionIndex {
    by_name: HashMap<String, Vec<Symbol>>,        // definitions 查询
    by_path: HashMap<PathBuf, Vec<Symbol>>,        // 增量更新
    callers: HashMap<String, Vec<CallEdge>>,       // callees of X
    callees: HashMap<String, Vec<CallEdge>>,       // callers of X
    deps: HashMap<String, Vec<DepEdge>>,           // 依赖图
    ast_cache: LruCache<PathBuf, Tree>,            // AST 缓存
}
```

- `definitions(symbol)` → `by_name.get(symbol)`，O(1)
- `callers(symbol)` → `callees.get(symbol)`，O(1) per edge
- `ast(path)` → `ast_cache.get(path)` 或 parse
- 每次查询 append `SymbolResolved` 事件（含 `query_source`），支持后续重放分析

## 与 KG 的关系

perception 的符号/边可注入 KG 作为子图，注入的是符号实体 + 关系边，不是 AST 节点：

- `Symbol` 作为 `MemoryEntity` 的一种 `EntityKind::CodeSymbol`
- `CallEdge` 作为 `MemoryRelation { kind: "calls" }`

KG（`alfred-memory`，语义实体层）与 perception 索引（`alfred-perception`，语法事实层）是两个独立图层，各自有独立 event log 流，不合并存储。KG 的 event sourcing 见 P-02 修正。

## 规模评估

| 维度 | alfred 典型规模 | 策略 |
|---|---|---|
| 文件数 | ~100-1000 | 增量更新，不全量重扫 |
| 符号数 | ~5k-50k | 内存 HashMap 足够 |
| CallEdge 数 | ~10k-100k | 邻接表内存无压力 |
| 事件量 | ~10k-100k/天 | SQLite append 无压力，定期 snapshot + 归档 |
| 查询频率 | 每次 agent turn 若干次 | 内存 O(1) 完胜 DB round-trip |

查询层全内存最优；Event Log 的价值在**可恢复/可观测/可重放**，不在查询加速；投影 + 快照的价值在**冷启动加速**。

## 实施步骤

前置：P-01 完成（tree-sitter 提取能力）、P-14 阶段 1 完成（`alfred-trace` 基础设施）。

1. `crates/alfred-perception/Cargo.toml` 加 `rusqlite` + `lru` 依赖
2. 新增 `crates/alfred-perception/src/store.rs`：
   - `PerceptionStore` 封装 SQLite 投影表
   - `init_schema()` / `upsert_symbols(path, Vec<Symbol>)` / `upsert_call_edges(path, Vec<CallEdge>)`
   - `load_all() -> PerceptionIndex`
   - `rebuild_from_events(event_range) -> PerceptionIndex`（从 P-14 EventLog 重放）
3. 新增 `crates/alfred-perception/src/events.rs`：
   - 定义 perception 事件类型（纳入 P-14 统一 Event trait）
   - 每次扫描/查询/失效产出事件，WAL 先写
4. `FileBasedPerceptionEngine` 改造：
   - 持有 `EventLog`（P-14）+ `PerceptionStore`（投影）+ `PerceptionIndex`（内存）
   - 启动：snapshot → replay events → 重建投影 → load 内存
   - `symbols`/`definitions`/`references`/`call_graph` 走内存 + append `SymbolResolved` 事件
   - `ast` 走 LRU 缓存
   - 文件变更 → append `CacheInvalidated` + `FileScanned` → 更新投影 + 内存
5. 新增 `crates/alfred-perception/src/kg_bridge.rs`：
   - `export_to_kg(&PerceptionIndex, &dyn MemoryEngine)` 注入符号/边为 `CodeSymbol` 实体
6. 测试：
   - 冷启动恢复：写入 → kill → 重启 → 查询一致
   - 增量更新：改文件 → 事件记录 → 查询反映新符号
   - 事件重放：给定 trace_id 重建 perception 状态
   - 触发点可观测：`FileScanned.triggered_by` 正确记录
   - KG 桥接：注入后 `kg_query` 能查到符号

## 验收

- 冷启动查询延迟 < 10ms（内存命中）
- kill -9 后重启，perception 状态从 event log 恢复
- 每次扫描的 `triggered_by` 可查（Startup/Watcher/Manual/AgentQuery）
- 给定 trace_id 能重放该 trace 内所有 perception 事件
- 文件变更后增量更新正确，事件落盘先于内存更新
- `kg_scoped_recall` 能关联代码符号与语义记忆
- AST 查询走 LRU 缓存，不入库
- `cargo test -p alfred-perception` 全绿，新增恢复/重放/触发点测试

## 不做清单

- ❌ AST 节点树入库（用 LRU 缓存）
- ❌ 引入图数据库（SQLite 投影 + 内存邻接表足够）
- ❌ perception 索引与 memory KG 合并存储（独立图层）
- ❌ 只存状态不存事件（违反 P-14 可恢复/可重放保障）
- ❌ 全量重 scan 替代增量更新（notify watcher 触发增量）
- ❌ 事件写入与业务执行分离（必须 WAL：先写事件再更新状态）