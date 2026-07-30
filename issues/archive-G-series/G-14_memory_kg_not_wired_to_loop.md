# G-14: 知识图谱与记忆系统未接入 AgentLoop — 有实现但不用

> 优先级：P1（已有实现被浪费）
> 创建日期：2026-07-29
> 关联：G-01（NoopMemoryEngine 默认填充）；P-02（memory 持久化）

## 问题

`alfred-memory` 有完整的知识图谱实现（7 实体类型 + 6 关系类型 + SQLite 持久化 + DAG），但 **AgentLoop 默认使用 `NoopMemoryEngine`**，知识图谱完全不被使用。已有的高质量实现被空壳替代。

## 证据

### alfred-memory 有完整实现

| 能力 | InMemory 实现 | SQLite 实现 |
|------|--------------|------------|
| 项目记忆 (CLAUDE.md) | ✅ lib.rs:160-189 | ✅ sqlite.rs:215-236 |
| 自动记忆 (store/recall) | ✅ lib.rs:192-215 | ✅ sqlite.rs:238-296 |
| 知识图谱 (kg_query/upsert) | ✅ lib.rs:219-317 | ✅ sqlite.rs:300-410 |
| 任务 DAG | ✅ lib.rs:319-411 | ✅ sqlite.rs:410-560 |
| 时间衰减 | ✅ 每小时 decay_factor | ✅ |
| hit_count boost | ✅ | ✅ |
| 6 种关系类型 | ✅ DependsOn/Calls/Implements/Contradicts/Supersedes/PartOf | ✅ |
| DOT 导出 | ✅ export_dag | ✅ |

### AgentLoop 默认用 NoopMemoryEngine

`crates/alfred-core/src/capability.rs:47-73` — `Capabilities::minimal()`:
```rust
memory: Arc::new(NoopMemoryEngine),  // ← 11 个方法全返回空值
```

`crates/alfred-sdk/src/builder.rs` — `AlfredBuilder::build()`:
```rust
// 不调用 with_memory() 时默认 NoopMemoryEngine
memory: caps.memory.clone(),  // ← NoopMemoryEngine
```

### AgentLoop 中的记忆注入点是空的

`crates/alfred-core/src/agent_loop.rs` — 记忆相关逻辑调用 `caps.memory`：
- `recall_auto` → 返回 `vec![]`（Noop）
- `kg_query` → 返回空结果（Noop）
- `task_frontier` → 返回 `vec![]`（Noop）

## 与参考产品对照

- **metacodes**：有 `KgRecall`/`KgRemember` 工具，LLM 可主动检索和存储知识图谱
- **claude-code**：有 `CLAUDE.md` 项目记忆 + system prompt 动态注入项目上下文
- **pi**：有 `SessionTree` + session 级记忆持久化

## 影响

- **知识图谱完全浪费**：实现了完整的 KG 但 AgentLoop 不用
- **记忆不工作**：agent 无法回忆之前的决策、错误、偏好
- **任务 DAG 不工作**：`task_frontier`/`task_update` 返回空，swarm 无法使用
- **项目记忆不加载**：CLAUDE.md 不被读取注入 system prompt

## 修复方案

1. **SDK builder 默认使用 InMemoryMemoryEngine**（而非 Noop）：
   ```rust
   memory: with_memory.unwrap_or_else(|| Arc::new(InMemoryMemoryEngine::new()))
   ```
2. **CLI/Server 默认使用 SqliteMemoryEngine**（持久化）
3. **AgentLoop 集成记忆**：
   - 每个 turn 开始时 `recall_auto` 注入相关记忆到 system prompt
   - tool dispatch 后 `store_auto` 记录关键决策
   - `kg_query` 在需要时检索知识图谱
4. **新增 KgRecall/KgRemember 工具**（参考 metacodes）：
   - LLM 可主动检索和存储知识图谱
5. **项目记忆注入**：`load_project_memory` 读取 CLAUDE.md 注入 system prompt

## 验收

- AgentLoop 每个 turn 的 system prompt 包含相关记忆
- `recall_auto` 返回之前 `store_auto` 存储的记忆
- `kg_query` 返回之前 `kg_upsert` 存储的实体
- CLAUDE.md 内容被加载到 system prompt 的 `MemoryContext` section
- `rg "NoopMemoryEngine" crates/alfred-sdk/src/ crates/alfred-cli/src/ crates/alfred-server/src/` 零匹配