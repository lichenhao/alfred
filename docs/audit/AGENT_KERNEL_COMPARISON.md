# Agent 内核横向对比调研报告

> **对比对象**：alfred · metacodes · claude-code · forgecode · pi
> **生成日期**：2026-07-29（初版）· v2~v4 更新（alfred 修复轮 1~3）· **2026-07-29 v5 更新**（alfred 第四轮修复 + 全项目深度能力嗅探）
> **颗粒度**：结构体/模块/文件级
> **方法**：源码静态分析（explorer agent 深度遍历 + 交叉验证）
> **v4 变更**：alfred 第三轮修复后逐项核验；新增 `MemoryLevel::ProjectGroup` + `SqliteMemoryEngine::distill` + real_llm/evaluation_suite 测试套件；测试 388
> **v5 变更**：alfred 第四轮修复后逐项核验（G-06/12/23 stub 不变，新增 session suspend/resume 脚手架 + 配置引擎 + 插件加载器 + cc 导入器，但均未接入 CLI/server）；**全项目深度能力嗅探**：对 claude-code/forgecode/metacodes/pi 进行模块级查漏补缺，新增 §10 跨项目深度能力矩阵（30+ 项此前遗漏的能力），修正 v4 文档中 SqliteSessionStore "已装配" 的不准确声明
> **v6 变更**：**"彻底修复完毕"谎言检测**——逐模块验证发现 12 项偷懒/简化/未接入实现（L-01~L-12），新增 §11 谎言检测报告；最严重：权限 scope 硬编码 `Exec`（L-05）、Plan 模式空壳不读取（L-07）、`NullUsageSink` 硬编码致成本预算 fuse 永不触发（L-11）

---

## 0. 项目速览

| 维度 | alfred | metacodes | claude-code | forgecode | pi |
|---|---|---|---|---|---|
| 语言 | Rust (Edition 2024) | Zig | TypeScript (Bun) | Rust | TypeScript (Node) |
| 体量 | 15 crates, ~388 tests | ~1MB 目标二进制 | ~1900 文件 / 512K+ 行 | ~20 crates | monorepo 6 packages |
| 定位 | 多租户 Agent 平台内核 | CC 级 CLI 精密复刻 | 商业旗舰 CLI | 可扩展 Coding Agent | 自扩展 Coding Agent |
| 架构成熟度 | 架构完整，**装配大幅贯通**（v3） | 架构完整且装配贯通 | 架构完整且装配贯通 | 架构完整且装配贯通 | 架构精简，扩展委托 |

### 成熟度判定矩阵

| 子系统 | alfred | metacodes | claude-code | forgecode | pi |
|---|---|---|---|---|---|
| LLM loop 实装 | ✅ | ✅ | ✅ | ✅ | ✅ |
| LLM loop 装配入 CLI | ✅ | ✅ | ✅ | ✅ | ✅ |
| 记忆 实装 | ✅ | ✅ | ✅ | ⚠️ 远程 | ❌ |
| 记忆 装配 | ⚠️ InMemory 已装配，Sqlite 仍未装配（v3） | ✅ | ✅ | ✅ | ❌ |
| 上下文压缩 实装 | ✅ | ✅ | ✅ | ✅ | ✅ |
| 上下文压缩 装配 | ✅ SimpleCompactor 已装配（v2 修复） | ✅ | ✅ | ✅ | ✅ |
| 代码感知 实装 | ✅ | ✅ | ❌ | ⚠️ 远程图 | ❌ |
| 代码感知 装配 | ✅ FileBasedPerceptionEngine 已装配（v3 修复） | ✅ | ❌ | ⚠️ | ❌ |
| Swarm 实装 | ⚠️ 结构（`todo!()` stub） | ✅ | ✅ | ❌ | ❌ |
| Swarm 装配 | ⚠️ `BaseAgent::run` 改为 `todo!()` 诚实 stub（v3） | ✅ | ✅ | ❌ | ❌ |
| 子代理 装配 | ✅ `AgentTool::new_with_deps` 已注册 CLI/server（v3 修复） | ✅ | ✅ | ✅ | ❌(扩展) |
| 验证系统 装配 | ✅ DefaultVerificationEngine 已装配（v3 修复） | ❌ | ✅ VERIFICATION_AGENT | ⚠️ 约定式 | ❌ |
| 权限 装配 | ✅ DefaultPermissionEngine 已装配（v2 修复） | ✅ | ✅ | ✅ restricted | ✅ 扩展 |
| 沙箱 装配 | ✅ DefaultSandboxEngine 已装配（v2 修复） | ⚠️ | ✅ | ⚠️ worktree | ✅ 扩展 |
| 事件溯源 装配 | ✅ server 装配 SqliteEventLog（v2 修复） | ✅ | ✅ | ❌ | ❌ |
| 多租户 | ✅ 结构 + tenant_id 贯通（v2 修复 G-15） | ⚠️ 部分 | ❌ | ⚠️ 工作区 | ❌ |
| 定时自动化 | ❌ | ❌ | ✅ PROACTIVE | ❌ | ❌ |

> **alfred v5 状态**：v4 的 6 修复 / 1 部分 / 2 诚实 stub 保持稳定。第四轮修复为**脚手架轮**：新增 session suspend/resume 数据模型（`SuspendInfo`/`PartialState`）、完整配置引擎（6 层加载 + 热重载 + 迁移框架）、插件加载器（`notify` 热重载 + cc 导入器）——但均**未接入** CLI/server 生产路径（`Continue`/`Sessions`/`Extensions`/`ImportCc` 命令为 `todo!()` 或 stub print）。**修正**：v4 文档声称 `SqliteSessionStore` "已装配"不准确——实际仅 `InMemorySess`（进程内）和 `DashMap`（server 内存注册表）在用，`SqliteSessionStore` 从未接入生产二进制。测试数保持 388。详见 §9 + §10。

---

## 1. LLM Loop Harness

### 1.1 架构形态对比

| 项目 | 形态 | 入口 | 异步模型 |
|---|---|---|---|
| alfred | 状态机 + mpsc channel | `AgentLoop::run_with_prompts` (`alfred-core/src/agent_loop.rs:57`) | tokio spawn, `ReceiverStream<AgentEvent>` |
| metacodes | while 循环 + 事件回调 | `agent_loop.zig:465 run()` | 单线程事件驱动，thread pool(8) 辅助 |
| claude-code | async generator | `query()` (`src/query.ts:307`) | Bun async, `while(true)` generator |
| forgecode | 循环 + hook 回调 | `orch.rs` main loop | tokio async |
| pi | 两层：无状态 loop + 有状态 harness | `runAgentLoop()` (`agent-loop.ts:94`) | Promise/async |

### 1.2 循环结构精细对比

**alfred** — 7 个显式 `ContinuePoint` 的显式状态机：
- `InterTurnGap` → `VerificationGate` → `StopBlocked` → `ForceContinue` → `MaxTokens` → `ToolDispatch` → `ErrorRecovery`
- `build_and_stream()` → `handle_stop()` → 分支 `StopAction::{Done, Continue, ToolDispatch}`
- 最大续写 3 次（`max_continuations`, `agent_loop.rs:1339`）
- **v3 修复**：`VerificationGate` 现装配 `DefaultVerificationEngine`（含 `CargoTestCheck`/`FileExistsCheck`/`NoSyntaxErrorCheck`），CLI/server 均已接入 → 验收门从 v2 的"Noop 空转"变为真实执行

**metacodes** — 最接近 CC 的循环结构：
- `while (turns < opts.max_turns)` 主循环
- 每轮：abort 检查 → 预算门 → `diag_turn_begin` → 系统提示组装（plan-mode + swarm addendum）→ 工具池过滤 → **自动压缩预检** → 流式请求 → 工具调度 → 轮间间隙
- `StopReason` 枚举：`end_turn/max_turns/aborted/tool_error/api_error/tool_loop/suspended/backgrounded/budget`
- **独有**：`backgrounded`（Ctrl+B 后台化）、`suspended`（挂起等待外部输入）、`tool_loop`（循环检测）

**claude-code** — 最复杂的循环，feature flag 密集：
- 预取（memory prefetch + skill discovery prefetch，非阻塞）→ compact boundary → tool result budget → snip → microcompact → autocompact → API 调用 → 工具调度 → stop hooks
- **独有**：`REACTIVE_COMPACT`（被动压缩）、`CONTEXT_COLLAPSE`（上下文折叠）、`HISTORY_SNIP`（模型主动裁剪历史）、`TOKEN_BUDGET`（ diminishing-returns 检测）、`CACHED_MICROCOMPACT`（缓存微压缩）
- Stop hooks 可 `preventContinuation` 或注入阻塞错误强制重循环

**forgecode** — 循环 + 生命周期 hook：
- `orch.rs` 主循环，`EventHandle` trait + `LifecycleEvent` 枚举驱动
- **独有**：**doom-loop 检测**（从对话签名检测陷入死循环）、`End` hook 可注入消息自续、`Notify` UI 握手防止 stdout 竞争
- `require_prior_read` 强制读后写

**pi** — 最简洁的两层设计：
- `agent-loop.ts`（无状态）：`runAgentLoop(prompts, context, config, emit, signal, streamFunction)` → `Promise<AgentMessage[]>`
- `AgentHarness`（有状态）：持有 session/tools/model/steering&followUp 队列
- `createLoopConfig` 配置 steering（注入引导消息）和 followUp（追加用户输入）队列
- **独有**：`ProxyMessageEventStream`（服务端代理 LLM 调用，带宽优化部分事件格式）

### 1.3 工具调度

| 项目 | 并行调度 | 串行调度 | 权限门 | 特殊机制 |
|---|---|---|---|---|
| alfred | ✅ `dispatch_tools` | ✅ | `DefaultPermissionEngine` ✅ 已装配（v2 修复） | `ToolUpdate` 跨轮注入；`AgentTool::new_with_deps` 已注册（v3 修复） |
| metacodes | ✅ thread_pool(8) | ✅ | `PermissionContext` | `ToolSearch` 延迟工具、`tool_pool_filter` 能力门控 |
| claude-code | ✅ `Promise.all` | ✅ | `useCanUseTool` hook | `ToolSearchTool` 延迟加载、`isConcurrencySafe` 标记 |
| forgecode | ⚠️ 单命令 mutex | ✅ | `PolicyEngine`（restricted 模式） | `Notify` 握手、doom-loop 检测 |
| pi | ✅ | ✅ | 扩展 hook `tool_call` | `afterToolCall` 结果审查 |

### 1.4 流式处理

| 项目 | 机制 |
|---|---|
| alfred | `AnthropicProvider` SSE → `AgentEvent` → mpsc channel(128) → `ReceiverStream` |
| metacodes | `stream.zig` + `stream_prefetch`（thread pool 辅助预取） |
| claude-code | API streaming + `microcompact` 边流边压缩 |
| forgecode | `stream_renderer` markdown 渲染 + tool progress |
| pi | `streamFunction` 抽象，`ProxyMessageEventStream` 远端代理流 |

---

## 2. 记忆与上下文管理

### 2.1 记忆架构对比

| 项目 | 记忆模型 | 存储 | 检索 | 作用域 |
|---|---|---|---|---|
| alfred | 3 通道（工作/情景/语义）+ KG + **ProjectGroup 跨项目共享层级**（v4） | `InMemoryMemoryEngine` 已装配（v2）；`SqliteMemoryEngine` 实装仍未装配二进制（v3 未变） | 相似度+KG评分；`distill` 启发式蒸馏已实装（v3 修复 G-18，SqliteMemoryEngine 同步实装 v4） | session/project/project_group/user（v4 新增 ProjectGroup） |
| metacodes | **TinyKG 为跨会话真相源** | SQLite KG | Cypher-like 查询 + 向量 | session/global（KG 持久） |
| claude-code | CLAUDE.md + `/memory` + memory prefetch | 文件系统 | 语义预取（非阻塞） | project/global/enterprise |
| forgecode | 远程索引服务 | `WorkspaceIndexRepository`（服务端） | `sem_search` 工具 | per-workspace |
| pi | 无独立记忆 | JSONL 会话树 | 无 | session-only |

### 2.2 上下文压缩

| 项目 | 机制 | 触发 | 装配 |
|---|---|---|---|
| alfred | `SimpleCompactor` ✅ 已装配（v2 修复） | `inter_turn_gap` 压力检查 | ✅ |
| metacodes | auto-compact 预检（project + summarize） | 每轮上下文压力评估 | ✅ |
| claude-code | **多层**：autocompact / reactive_compact / microcompact / context_collapse / history_snip / cached_microcompact | 主动+被动+模型主动 | ✅ |
| forgecode | `compact` domain + truncation transformers | 对话长度阈值 | ✅ |
| pi | `compact` util（token 估算）+ 扩展 hook `session_before_compact` | token 阈值 | ✅ |

### 2.3 会话持久化与恢复

| 项目 | 持久化 | 恢复 | 分支 |
|---|---|---|---|
| alfred | `SqliteSessionStore` 实装但**未接入**生产（v5 修正）；`InMemorySess`/`DashMap` 在用 | ❌ `Continue`/`Sessions` 为 `todo!()`（v5） | ❌ |
| metacodes | `transcript.zig`（含 tool_use/result） | loadable resume（内存注册表未持久——已知 gap） | ❌ |
| claude-code | session memory + `tengu_session_memory` | ✅ resume | worktree 隔离 |
| forgecode | conversation repo（JSONL/DB） | ✅ | git worktree sandbox |
| pi | **append-only JSONL 会话树** | ✅ | ✅ **分支/树形**（`session-manager` tree 结构） |

> **pi 的会话树**是其独特优势：每个会话是树节点，支持分支探索和 compaction，比其他项目的线性会话更适合"假设分支"式工作流。

### 2.4 预取与上下文增强

- **claude-code**：`startRelevantMemoryPrefetch`（非阻塞，API 调用前启动）+ `skillPrefetch.startSkillDiscoveryPrefetch`——**唯一实现预测性上下文预取**
- **metacodes**：`stream_prefetch` 辅助流式预取
- **alfred**：`MemoryEngine` 检索已装配（`InMemoryMemoryEngine`）；`distill` 启发式蒸馏已实装（v3 修复 G-18，v4 `SqliteMemoryEngine::distill` 同步实装）；新增 `MemoryLevel::ProjectGroup` 跨项目知识共享层级（v4）
- **forgecode/pi**：无预取

---

## 3. 代码智能：Tree-sitter / LSP / Graph

### 3.1 能力矩阵

| 项目 | Tree-sitter | LSP | 知识图谱 | 装配状态 |
|---|---|---|---|---|
| alfred | ✅ `alfred-perception` | ❌ | ✅ CallGraph + AST | ✅ FileBasedPerceptionEngine 已装配（v3 修复） |
| metacodes | ✅ 本地 AST | ✅ `src/lsp/` | ✅ **TinyKG** | ✅ |
| claude-code | ❌ | ✅ `LspManager` 服务 | ❌ | ✅ |
| forgecode | ❌ | ❌ | ✅ 远程图（Node+Relation） | ⚠️ 远程 |
| pi | ❌ | ❌ | ❌ | ❌ |

### 3.2 详细对比

**alfred-perception**（`crates/alfred-perception/`）：
- `ast.rs` — Tree-sitter AST 解析
- `callgraph.rs` — 调用图构建
- `deps.rs` — 依赖分析
- `PerceptionStore` 发射 `FileScanned`/`CallGraphBuilt` 事件
- **v3 修复**：`FileBasedPerceptionEngine::new(".")` 已在 CLI `headless.rs:405` 和 server `engine.rs:315` 装配，`NoopPerceptionEngine` 仅保留在 `test_support.rs` 供测试使用

**metacodes** — **最完整的本地代码智能**：
- Tree-sitter 本地 AST 解析
- `src/lsp/` — LSP 集成
- **TinyKG**（`src/kg/`）：SQLite 持久化知识图谱，作为**跨会话真相源**
  - `kg_client.zig` — Cypher-like 查询
  - `kg_autosync.zig` — 自动同步
  - `kg_plan_commit.zig` — plan DAG 提交到 KG
  - `kg_tools.zig` — KG 工具暴露给模型
  - 节点：Entity/Concept/File/Symbol；边：CALLS/REFERENCES/DEPENDS_ON
- **独有**：KG 同时承载记忆 + plan DAG + 任务协调（替代 flat task files）

**claude-code**：
- `LspManager` 服务——LSP 集成（诊断、定义跳转）
- **无 tree-sitter**，**无知识图谱**
- `codeIndexing` utility——基础索引
- 依赖模型理解代码，无结构化代码智能

**forgecode** — 远程图模型：
- `NodeData` + `Relation`（CALLS/EXTENDS/IMPLEMENTS等）proto 定义
- `WorkspaceIndexRepository.search`——语义代码搜索（服务端）
- `sem_search` 工具暴露给模型
- 客户端无本地 tree-sitter/LSP——**完全依赖远程索引服务**

**pi**：完全无代码智能。依赖模型 + grep 工具。

### 3.3 Graph 化增强对比

| 增强类型 | alfred | metacodes | claude-code | forgecode | pi |
|---|---|---|---|---|---|
| 记忆图谱化 | ✅ KG 评分 | ✅ TinyKG | ❌ | ❌ | ❌ |
| 会话图谱化 | ❌ | ✅ plan DAG | ❌ | ❌ | ✅ 会话树 |
| 知识图谱化 | ✅ CallGraph | ✅ TinyKG | ❌ | ✅ 远程 | ❌ |
| 图谱查询语言 | ❌ | ✅ Cypher-like | ❌ | ❌ | ❌ |

> **metacodes 的 TinyKG 是最激进的图谱化设计**：将记忆、会话（plan DAG）、知识统一为图，用图查询替代文件检索。alfred 有类似设计但未装配。

---

## 4. Plan / Goal / Subagent / Swarm

### 4.1 规划能力

| 项目 | Plan 模式 | Goal 分解 | Todo/任务 | 持久化 |
|---|---|---|---|---|
| alfred | ✅ plan mode | ✅ `Commander::decompose_goal`（`todo!()` stub，v3） | ❌ | ❌ |
| metacodes | ✅ plan-mode 指令 | ✅ KG plan DAG | ✅ | ✅ KG |
| claude-code | ✅ plan mode | ✅ `TodoWrite` | ✅ `TodoWrite` | session |
| forgecode | ✅ `plan_create` service | ⚠️ | ✅ `todo_write` | conversation |
| pi | ❌（扩展实现） | ❌ | ❌ | ❌ |

### 4.2 子代理

| 项目 | 机制 | 隔离 | 装配 |
|---|---|---|---|
| alfred | `AgentTool::new_with_deps` | fresh context | ✅ CLI/server 均已注册（v3 修复 G-04） |
| metacodes | `context:fork` skill | fresh context | ✅ |
| claude-code | `AgentTool` + `forkedAgent` | worktree 可选 | ✅ |
| forgecode | `Task` tool + sage/muse 子代理 | agent 定义 | ✅ |
| pi | ❌（无内置，扩展示例存在） | — | ❌ |

**forgecode 子代理特色**：
- 预定义角色：`forge`（主）、`sage`（探索）、`muse`（创意）
- Agent 结构体含 `compact`/`tools`/`max_requests`/`initiator`（Copilot 计费优化）

**claude-code 子代理特色**：
- `BUILTIN_EXPLORE_PLAN_AGENTS`（GrowthBook `tengu_amber_stoat`）——内置 explore/plan 代理
- `VERIFICATION_AGENT`（`tengu_hive_evidence`）——验证代理
- worktree 隔离可选

### 4.3 Swarm / 多代理编排

| 项目 | Swarm 模型 | 角色 | 任务分配 | 通信 | 装配 |
|---|---|---|---|---|---|
| alfred | Commander/Officer/Soldier | 3 层 | decompose_goal（`todo!()`） | `SharedBattlefield` | ⚠️ `BaseAgent::run` 改为 `todo!()` 诚实 stub（v3） |
| metacodes | Swarm teammates | 可配置 | **DAG self-claim**（原子租约） | Mailbox 协议 | ✅ |
| claude-code | `TEAMMEM` + Coordinator | 可配置 | task-file | SendMessage / UDS inbox | ✅ feature-gated |
| forgecode | ❌ | — | — | — | ❌ |
| pi | ❌ | — | — | — | ❌ |

**metacodes swarm 独有优势**：
- **DAG self-claim**：任务以 DAG 节点存在 KG 中，代理原子认领（租约机制）
- **vs cc task-file**：cc 用平面任务文件，metacodes 用图结构支持依赖关系
- Mailbox 协议跨进程互操作（camelCase 兼容 cc）
- 已知 gap：租约 TTL 续期未实现，跨进程恢复不完整

**alfred swarm 问题**：
- 结构存在（Commander/Officer/Soldier）但 `BaseAgent::run` 现为 `todo!()` 诚实 stub（v3 修复，从 v2 的 `fs.write` 伪实现改为 panic 诚实暴露）
- `decompose_goal` 同样改为 `todo!()`（`commander.rs:302`）
- 语义正确：不再有伪实现误导，但 swarm 编排功能仍未实装

### 4.4 多代理组合工作模式

| 模式 | alfred | metacodes | claude-code | forgecode | pi |
|---|---|---|---|---|---|
| 主从委派 | ⚠️ 结构（`todo!()`） | ✅ | ✅ | ✅ | ❌ |
| 并行 swarm | ⚠️ 结构（`todo!()`） | ✅ DAG | ✅ TEAMMEM | ❌ | ❌ |
| 探索-计划-执行 | ❌ | ✅ skill | ✅ 内置代理 | ⚠️ sage/muse | ❌ |
| 验证代理 | ✅ 已装配（v3） | ❌ | ✅ VERIFICATION_AGENT | ❌ | ❌ |
| 人机混合 swarm | ❌ | ✅ 人可作 teammate | ❌ | ❌ | ❌ |

---

## 5. 自动模式切换

| 项目 | 模式 | 切换机制 | 自动切换 | 装配 |
|---|---|---|---|---|
| alfred | plan/default/... | ❌ | ❌ | ❌ |
| metacodes | plan-mode addendum | 系统提示注入 | ⚠️ | ✅ |
| claude-code | default/plan/accept-edits + **auto** | `BASH_CLASSIFIER` + `TRANSCRIPT_CLASSIFIER` + `tengu_auto_mode_config` | ✅ **分类器驱动** | ✅ |
| forgecode | restricted/unrestricted | `-u` flag / config | ❌ | ✅ |
| pi | ❌ | 扩展示例 | ❌ | ❌ |

**claude-code 独有**：
- `BASH_CLASSIFIER`——分析 bash 命令决定是否需要确认
- `TRANSCRIPT_CLASSIFIER`——分析对话流决定模式
- `tengu_auto_mode_config`（GrowthBook）——运行时自动模式配置
- 这是最接近"自动模式切换"的实现

**forgecode**：
- `restricted`（默认，`PolicyEngine` 激活）vs `unrestricted`（`-u`，bypass sandbox）
- 非智能切换，用户显式控制

---

## 6. 前沿能力对比

### 6.1 定时自动化能力

| 项目 | 能力 | 机制 | 装配 |
|---|---|---|---|
| alfred | ❌ | — | ❌ |
| metacodes | ❌ | — | ❌ |
| claude-code | ✅ | `PROACTIVE` flag + `SleepTool` + `KAIROS`（channels/github-webhooks/push-notification）+ `AGENT_TRIGGERS`/`AGENT_TRIGGERS_REMOTE` + `tengu_surreal_dali` | ✅ |
| forgecode | ❌ | `forge_ci` 生成 cron GitHub Actions（CI 产物，非 agent 运行时） | ❌ |
| pi | ❌ | — | ❌ |

**claude-code 的定时自动化是行业唯一实装**：
- `SleepTool`——代理可主动休眠等待
- `PROACTIVE`——主动行为 flag
- `KAIROS`——定时调度 + GitHub webhook 触发 + push notification
- `AGENT_TRIGGERS` / `AGENT_TRIGGERS_REMOTE`——事件驱动触发代理
- `tengu_surreal_dali`——远程触发 GrowthBook flag

### 6.2 租户知识共享与隔离

| 项目 | 租户模型 | 隔离机制 | 知识共享 | 装配 |
|---|---|---|---|---|
| alfred | `SessionManager` per-tenant | session-scoped memory/KG | ⚠️ 结构有 `ProjectGroup` 层级（v4），但未装配到生产 | ✅ tenant_id 贯通（v2 修复 G-15，v3 保持） |
| metacodes | per-session 隔离 | App arena + PermissionContext + Conversation per-session | ❌（`answer_queue`/`recorder` 进程全局——已知 gap） | ⚠️ |
| claude-code | enterprise/project/global 层级 | CLAUDE.md scope | ✅ enterprise 层共享 | ✅ |
| forgecode | per-workspace | WorkspaceId + WorkspaceHash + UserId + ApiKey | ❌ 跨工作区无共享 | ✅ |
| pi | per-instance | process/cwd 隔离 | ❌ | ❌ |

**alfred 独有设计**：
- `SessionManager` 支持多租户
- session-scoped memory/KG 实现租户隔离
- **v4 新增**：`MemoryLevel::ProjectGroup` 层级（`alfred-proto/src/memory.rs:69`）——设计用于跨同一人的多个关联项目共享编码习惯/风格偏好；`SqliteMemoryEngine` 已支持该层级的存储/检索（`sqlite.rs:141,150`）；但未接入生产二进制
- **残留 gap**：跨租户知识共享结构已具备但未装配到生产 loop

**claude-code 的三层知识共享**：
- enterprise（组织级）→ project（项目级）→ global（用户级）
- CLAUDE.md scope 机制实现层级共享
- 这是**唯一实装的知识共享**

### 6.3 人 + AI 跨组织协同

| 项目 | 能力 | 机制 |
|---|---|---|
| alfred | ❌ | — |
| metacodes | ✅ | **人可作为 swarm teammate**（worktree 隔离 + Mailbox 协议）+ `push_notification` 工具 |
| claude-code | ⚠️ | `KAIROS_PUSH_NOTIFICATION` + bridge remote（但非 teammate 模型） |
| forgecode | ❌ | — |
| pi | ❌ | — |

**metacodes 独有**：
- Swarm teammate 不限于 AI——人可作为 teammate 节点
- Mailbox 协议跨进程互操作（camelCase 兼容 cc）
- worktree 隔离人/AI 工作空间
- `push_notification.zig` 主动通知

### 6.4 MCP（Model Context Protocol）

| 项目 | MCP 客户端 | MCP 服务端 | 装配 |
|---|---|---|---|
| alfred | ❌ Noop → EmptyMcpRegistry（诚实 Err，v3 未变） | ❌ | ❌ (G-05) |
| metacodes | ✅ `src/mcp/` | ❌ | ✅ |
| claude-code | ✅ `CHICAGO_MCP` | ❌ | ✅ |
| forgecode | ❌ | ❌ | ❌ |
| pi | ❌ | ❌ | ❌ |

### 6.5 验证与沙箱

| 项目 | 验证系统 | 沙箱 | 装配 |
|---|---|---|---|
| alfred | ✅ `alfred-verification`（确定性否决 + LLM judge）✅ 已装配（v3） | ✅ `alfred-sandbox`（path/cmd/net） | ✅ 双真实引擎（v3 修复） |
| metacodes | ❌ | ⚠️ Linux bubblewrap 排除 | — |
| claude-code | ✅ `VERIFICATION_AGENT` | ✅ permission + worktree | ✅ |
| forgecode | ⚠️ 约定式（require_prior_read + snaps undo） | ⚠️ git worktree sandbox（非 OS 级） | ✅ |
| pi | ❌ | ✅ 扩展（`@anthropic-ai/sandbox-runtime`：macOS sandbox-exec / Linux bubblewrap）+ Gondolin micro-VM | ✅ 扩展 |

**alfred 验证系统设计最完整**（确定性否决 + LLM judge + `CustomCheck` 扩展），**v3 已装配** `DefaultVerificationEngine`（CLI `headless.rs:406` + server `engine.rs:316`），`NoopVerificationEngine` 仅保留在 `test_support.rs`。`VerificationGate` 现执行真实验收检查。

**pi 沙箱最多样**：sandbox-exec / bubblewrap / Gondolin micro-VM（QEMU）/ Docker / OpenShell——但全委托扩展。

### 6.6 权限系统

| 项目 | 模型 | 粒度 | 装配 |
|---|---|---|---|
| alfred | `DefaultPermissionEngine` deny-first ✅ 已装配（v2 修复） | path/cmd/net | ✅ |
| metacodes | `PermissionContext` | path/cmd | ✅ |
| claude-code | `useCanUseTool` hook + rules | tool/arg 级 | ✅ |
| forgecode | `PolicyEngine`（Read/Write/Execute/Fetch Rule） | tool/arg 级 | ✅ restricted 模式 |
| pi | 扩展 hook `tool_call` | tool 级 | ✅ 扩展 |

### 6.7 其他前沿能力

| 能力 | 实现方 | 详情 |
|---|---|---|
| 事件溯源/可追溯 | alfred（`EventSink` + `SqliteEventLog` ✅ server 已装配 v2）、metacodes（`EventJournal` bounded） | 每 `AgentEvent` 包裹 `EventEnvelope{id,turn_index,trace_id}` |
| 插件热加载 | alfred（`PluginLoader`）、claude-code（marketplace）、pi（扩展热重载 `/reload`）、forgecode（skills） | |
| AgentCore C ABI | metacodes（`abi_v1.zig` 1097 行） | 编译时边界检查，第三方宿主嵌入 |
| Daemon 多进程 | metacodes（`serve` + UDS + SessionRegistry）、claude-code（`DAEMON` + bridge）、pi（Radius + Supervisor） | |
| 录制-回放测试 | metacodes（`recorder.zig`）、alfred（设计含） | |
| 真实 LLM 黑盒测试 | alfred（`tests/real_llm_blackbox_tests.rs` 12 tests，v4 新增）、alfred（`tests/evaluation_suite_tests.rs` 19 tests，v4 新增） | 真实 LLM 端到端验证：文件创建/编辑/搜索/bash/git/多轮/错误恢复/安全/记忆 |
| 数据生成管道 | forgecode（`DataGenerationApp` JSONL 批处理） | |
| 语音输入 | claude-code（`src/voice/`） | |
| Vim 模式 | claude-code（`src/vim/`） | |
| IDE Bridge | claude-code（`src/bridge/` ~30 文件，JWT auth） | |

---

## 7. 关键发现与洞察

### 7.1 alfred 的装配修复进展（v5 重新审计）

v4 审计后第四轮修复为**脚手架轮**——新增 session suspend/resume 数据模型、配置引擎、插件加载器，但 G 系列 9 个核心 issue 状态**全部保持不变**。`Capabilities::builder()` 模式持续稳定。

| Issue | v4 状态 | v5 状态 | 证据 |
|---|---|---|---|
| G-01 EventSink | ✅ 修复 | ✅ **修复**（保持） | ✅ **修复**（保持） | `engine.rs:324-329` server `new_production` 装配 `SqliteEventLog`；CLI 用 `NullEventSink`（诚实空实现） |
| G-02 权限/沙箱/会话/压缩 | ✅ 修复 | ✅ **修复**（保持） | ✅ **修复**（保持）* | `headless.rs:402-403` + `engine.rs:312-313` 装配 `DefaultPermissionEngine`/`DefaultSandboxEngine`/`ProdSess`/`SimpleCompactor`。*注：G-02 的 "sess" 修复是 in-memory session shell，非 SqliteSessionStore（见 v5 修正） |
| G-03 SSE 事件 | ✅ 修复 | ✅ **修复**（保持） | ✅ **修复**（保持） | `event.rs:58,95-101` EventEnvelope 含 type/trace_id/turn_index；`router.rs:160,188` 使用 `envelope.r#type`；生命周期事件完整 |
| G-04 子代理工具 | ✅ 修复 | ✅ **修复**（保持） | ✅ **修复**（保持） | `headless.rs:120-129` + `engine.rs:157-172` 注册 `AgentTool::new_with_deps` |
| G-05 MCP | ⚠️ 部分 | ⚠️ **部分**（未变） | ⚠️ **部分**（未变） | `mcp.rs:81` `EmptyMcpRegistry` 返回诚实 `Err`；无真实 MCP transport |
| G-06 Swarm LLM | ⚠️ 诚实 stub | ⚠️ **诚实 stub**（保持） | ⚠️ **诚实 stub**（保持） | `agent.rs:182` `todo!()` |
| G-10 Skill 执行 | ⚠️ 设计委托 | ⚠️ **设计委托**（保持） | ⚠️ **设计委托**（保持） | `exec.rs:540-567` 返回 SKILL.md 文本给 LLM |
| G-14 Memory | ⚠️ 部分 | ⚠️ **部分**（v4 增强） | ⚠️ **部分**（保持） | `InMemoryMemoryEngine` 已装配；`distill` 已实装；`ProjectGroup` 层级；Sqlite 仍未接入生产二进制 |
| G-15 多租户 | ✅ 修复 | ✅ **修复**（保持） | ✅ **修复**（保持） | `session_mgr.rs` `tenant_id` 贯通 |

**v2 残留问题在 v3 的状态**：

| 编号 | v2 问题 | v3 状态 | 证据 |
|---|---|---|---|
| G-16 | `EngineHandle::new_mock()` 回退路径 | ✅ **修复** | `engine.rs` 中 `new_mock()` 已删除；`AppState::new_mock()`（`router.rs:35-42`）改为调用 `EngineHandle::new_production(temp_dir())`——测试用真实 production engine，不再有 MockPerm/MockSandbox |
| G-17 | `headless.rs:403 run_server` 死代码 | ✅ **修复** | `headless.rs` 中 `run_server` 函数已删除，无 `AppState::new_mock()` 调用 |
| G-18 | `MemoryEngine::distill` trait 默认返回空 vec | ✅ **修复** | `memory.rs:49-53` `distill` 是 trait 必需方法（无默认实现）；`InMemoryMemoryEngine` 实现了真实启发式蒸馏（`memory.rs:193-254`，提取 Pitfall/Decision/Pattern） |
| G-19 | `AlfredBuilder::build()` 填 Noop perception/verification | ✅ **修复** | `builder.rs:263-264` perception/verification 改为 `ok_or(AlfredBuildError::MissingCapability)`——必需显式注入，不再有 Noop 默认 |
| G-20 | `UiSink::interact` 推 `MessageDelta` 而非 `UiPending` | ✅ **修复** | `ui_sink.rs:114` 推送 `AgentEvent::UiPending { panel }`，oneshot 等待 respond |
| G-21 | CLI/server 用 `NoopPerceptionEngine` | ✅ **修复** | `headless.rs:405` + `engine.rs:315` 装配 `FileBasedPerceptionEngine::new(...)`；`alfred-perception` 已加入 CLI/server `Cargo.toml` |
| G-22 | CLI/server 用 `NoopVerificationEngine` | ✅ **修复** | `headless.rs:406` + `engine.rs:316` 装配 `DefaultVerificationEngine::new()`；`alfred-verification` 已加入 CLI/server `Cargo.toml` |

**仍未接入二进制的真实 crate**（v4 保持 1 个）：

| Crate | 真实实现 | 二进制装配 | v4 状态 |
|---|---|---|---|
| `alfred-perception` | `FileBasedPerceptionEngine` | ✅ 已装配 | v3 修复，v4 保持 |
| `alfred-verification` | `DefaultVerificationEngine` | ✅ 已装配 | v3 修复，v4 保持 |
| `alfred-memory`（Sqlite） | `SqliteMemoryEngine` | ❌ 仍未装配 | `InMemoryMemoryEngine` 用于生产；Sqlite 用于测试 + `distill` 实装同步（v4），但非生产二进制 |

**v4 新增/确认的改善**：

| 领域 | v3 状态 | v4 改善 | 证据 |
|---|---|---|---|
| 记忆层级 | Session/Project/User | 新增 `ProjectGroup` 跨项目共享层级 | `alfred-proto/src/memory.rs:69`；`SqliteMemoryEngine` 支持 `project_group` 存储检索（`sqlite.rs:141,150`） |
| SqliteMemoryEngine::distill | 未实装 | 同步实装启发式蒸馏 | `sqlite.rs:796-850`（与 `InMemoryMemoryEngine::distill` 逻辑一致） |
| 真实 LLM 测试 | 无 | 新增 12 个真实 LLM 黑盒测试 | `tests/real_llm_blackbox_tests.rs`（文件创建/编辑/搜索/bash/git/多轮/错误恢复/安全/记忆） |
| 能力评测测试 | 无 | 新增 19 个能力评测测试 | `tests/evaluation_suite_tests.rs`（文件/感知/依赖图/搜索/bash/git/多轮/记忆/错误恢复/安全/并行/DAG） |

**v4 确认的残留问题**（与 v3 相同，无变化）：

| 编号 | 问题 | 证据 | 严重度 |
|---|---|---|---|
| G-06 | `BaseAgent::run` `todo!()` | `agent.rs:182` | 中 |
| G-12 | `LlmPrejudge` `todo!()` | `model.rs:200` | 中 |
| G-23 | `decompose_goal` `todo!()` | `commander.rs:302` | 中 |
| G-24 | `SqliteMemoryEngine` 未接入生产二进制 | `headless.rs:404`/`engine.rs:314` | 中 |
| G-10 | `SkillTool` 返回文本 | `exec.rs:556-559` | 低 |
| G-05 | MCP 无真实 transport | `mcp.rs` | 低 |

**净评估**：v4 的"几乎全装配，剩余为诚实 stub + 持久化 gap"状态在 v5 保持稳定。第四轮修复为**脚手架轮**——构建了 session suspend/resume 数据模型、配置引擎（6 层加载 + 热重载）、插件加载器（`notify` 热重载 + cc 导入器），但均**未接入** CLI/server 生产路径。**修正 v4 文档不准确**：`SqliteSessionStore` 从未接入生产二进制（v4 文档误报"已装配"）。现在有**两个并行的持久化 gap**：`SqliteMemoryEngine`（G-24）和 `SqliteSessionStore`（v5 新发现）——两者均有完整实装 + 测试，但均未接入 CLI/server。测试数保持 388。

**v5 新增的脚手架（已实装但未接入 CLI/server）**：

| 能力 | 实装位置 | 接入状态 |
|---|---|---|
| Session suspend/resume 数据模型 | `alfred-proto/src/session.rs:65-83`（`SuspendInfo`/`PartialState`/`SessionModeSnapshot`） | ❌ CLI `Continue`/`Sessions` = `todo!()`（`main.rs:46,49`） |
| `SqliteSessionStore`（跨重启持久化） | `alfred-infra/src/session_store.rs`（bincode blob + 索引） | ❌ 仅测试用；生产用 `InMemorySess`/`DashMap` |
| 配置引擎（6 层加载 + 热重载 + 迁移） | `alfred-config/src/engine.rs`（`DefaultConfigEngine`） | ❌ CLI/server 未调用 |
| 插件加载器（`notify` 热重载） | `alfred-extensions/src/loader.rs`（`PluginLoader`） | ❌ CLI `Extensions` = stub print（`main.rs:54-63`） |
| claude-code 插件导入器 | `alfred-extensions/src/import_cc.rs`（`import_claude_code`） | ❌ CLI `ImportCc` = stub print（`main.rs:65-70`） |

### 7.2 metacodes 的 KG 统一模型是最激进设计

metacodes 用 **TinyKG 替代了所有平面存储**：记忆、plan DAG、任务协调统一为图。这是比 claude-code（文件+session memory）和 alfred（3 通道+KG 已装配但 Sqlite 未持久化）更前沿的设计。DAG self-claim 的原子租约机制也优于 cc 的 task-file 模型。**alfred v4 新增 `ProjectGroup` 层级**（跨项目共享），在结构上逼近 claude-code 的 enterprise 层共享，但仍未装配到生产。

### 7.3 claude-code 仍是功能最密集的旗舰

- **唯一实装定时自动化**（PROACTIVE + KAIROS + AGENT_TRIGGERS）
- **唯一实装自动模式切换**（分类器驱动）
- **最密集的 feature flag**（40+ flag，GrowthBook 运行时控制）
- 多层上下文压缩（6 种机制叠加）
- 内置 explore/plan/verification 代理

### 7.4 forgecode 的差异化在远程图 + doom-loop 检测

- 远程知识图谱（Node+Relation proto）——客户端轻量，服务端重
- doom-loop 检测——唯一显式死循环检测
- 多角色子代理（sage/muse）+ Copilot 计费优化（`initiator` context）
- OAuth 多策略（API key / device code / browser redirect）

### 7.5 pi 的差异化在会话树 + 扩展系统

- **append-only JSONL 会话树**——唯一支持分支探索的会话模型
- 扩展系统是最强的自扩展机制——custom tools/commands/shortcuts/widgets/compaction hooks
- Radius + Supervisor 多实例管理
- 但缺乏所有重能力（无记忆/代码智能/swarm/MCP/规划）

### 7.6 尚未被任何项目充分解决的 frontier 能力

| 能力 | 现状 | 最接近者 |
|---|---|---|
| **定时自动化** | 仅 claude-code 有 PROTOTYPE 级 | claude-code |
| **租户知识共享** | 仅 claude-code 有 enterprise 层，但非图结构 | claude-code |
| **人+AI 跨组织协同** | 仅 metacodes 有人作 teammate，但非跨组织 | metacodes |
| **图结构知识共享** | metacodes TinyKG 有潜力但单租户 | metacodes |
| **多租户图隔离+共享** | alfred 有隔离 + `ProjectGroup` 结构（v4）但未装配；metacodes 有图无多租户 | — |
| **代理自证正确性** | alfred 验证系统已装配（v3），cc 有验证代理 | claude-code |
| **跨会话学习/迁移** | alfred `distill` 启发式蒸馏已实装（v3/v4），但仅关键词匹配非 LLM 驱动 | alfred |
| **成本/预算优化** | metacodes 有 budget stop，cc 有 token budget，forgecode 有 Copilot initiator | claude-code |

---

## 8. 对 alfred 的建议优先级

基于对比，alfred 应按以下优先级行动：

### P0：修复剩余装配断裂（v4 更新）
- v1 的 G 系列 backlog 已完成约 85%（6/9 修复，1/9 部分，2/9 诚实 stub），v4 无新增修复但增强了记忆系统。剩余优先级：
- **P0-a**：接入 `SqliteMemoryEngine` 到 CLI/server 生产路径（替换 `InMemoryMemoryEngine`）→ 跨重启持久记忆 + KG 持久化 + `ProjectGroup` 层级生效
- **P0-b**：实现 `BaseAgent::run` LLM 集成（G-06，当前 `todo!()`）→ 真正的 swarm 编排
- **P0-c**：实现 `decompose_goal` LLM 集成（G-23，当前 `todo!()`）→ swarm 目标分解
- **P0-d**：实现 `LlmPrejudge` async 重构（G-12，当前 `todo!()`）→ 模型复杂度预判
- 预估剩余 ≈12h

### P1：差异化补齐
- **多租户 + KG 共享**：v4 已新增 `MemoryLevel::ProjectGroup` 层级结构（`alfred-proto/src/memory.rs:69`），`SqliteMemoryEngine` 已支持该层级的存储/检索（`sqlite.rs:141,150`）。下一步：接入 `SqliteMemoryEngine` 到生产 → `ProjectGroup` 层级自动生效 → 实现跨同一人多个项目的编码习惯/风格偏好共享。这是无人占领的 frontier。
- **Swarm 实装**：`BaseAgent::run` + `decompose_goal` 的 `todo!()` stub 需要实装为 LLM 驱动。参考 metacodes 的 DAG self-claim 模型。
- **distill 升级**：当前 `distill` 为关键词匹配启发式（`memory.rs:208-227`），可升级为 LLM 驱动的记忆蒸馏。

### P2：前沿能力跟进
- 定时自动化：参考 cc 的 PROACTIVE + KAIROS 模型
- 人+AI 协同：参考 metacodes 的 teammate 模型
- 自动模式切换：参考 cc 的分类器模型

### P3：架构优势保持
- 会话树：参考 pi 的分支模型
- DAG swarm：参考 metacodes 的 self-claim 租约（`todo!()` stub 需实装）
- Doom-loop 检测：参考 forgecode 的签名检测

---

## 9. alfred 修复进展追踪（v1 → v2 → v3 → v4）

### 9.1 修复时间线

| 轮次 | 日期 | 范围 | 结果 |
|---|---|---|---|
| v1 审计 | 2026-07-29 | 全项目 5 方对比 | 发现 alfred `Capabilities::minimal()` 系统性装配断裂，9 个 G 系列 issue + 19 issue backlog |
| alfred 修复轮 1 | 2026-07-29 | G 系列 backlog | `minimal()` 消除，改为 `builder()`；G-01/02/03/15 修复；G-04/05/14 部分；G-06/10 未动 |
| v2 重新审计 | 2026-07-29 | alfred 源码逐项核验 | 4 修复 / 3 部分 / 2 损坏；发现 4 个新残留问题（G-16~19） |
| alfred 修复轮 2 | 2026-07-29 | v2 残留问题 | G-04/16/17/18/19/20/21/22 修复；G-06/12/23 改为 `todo!()` 诚实 stub；perception/verification/AgentTool 全部接入 |
| v3 重新审计 | 2026-07-29 | alfred 源码逐项核验 | 6 修复 / 1 部分 / 2 诚实 stub；测试 388 passed |
| alfred 修复轮 3 | 2026-07-29 | 记忆系统增强 + 测试基础设施 | `MemoryLevel::ProjectGroup` 新增；`SqliteMemoryEngine::distill` 实装；real_llm/evaluation_suite 测试套件新增（31 tests） |
| v4 重新审计 | 2026-07-29 | alfred 源码逐项核验 | v3 状态稳定，无回退；记忆系统增强确认；测试 388 passed |
| alfred 修复轮 4 | 2026-07-29 | 脚手架轮 | session suspend/resume 数据模型 + 配置引擎 + 插件加载器 + cc 导入器；均未接入 CLI/server |
| v5 重新审计 | 2026-07-29 | alfred 源码逐项核验 + 全项目深度能力嗅探 | G 系列状态不变；修正 SqliteSessionStore 误报；新增 §10 跨项目深度能力矩阵（30+ 项遗漏能力）；测试 388 passed |

### 9.2 v1 → v2 → v3 → v4 → v5 G 系列 issue 状态变迁

```
v1→v2                            v2→v3                          v3→v4                          v4→v5
────────────────────────────────────────────────────────────────────────────────────────────────────────
G-01  ❌→✅ FIXED               ✅保持                         ✅保持                         ✅保持
G-02  ❌→✅ FIXED               ✅保持                         ✅保持                         ✅保持（*修正：sess=in-memory）
G-03  ❌→✅ FIXED               ✅保持                         ✅保持                         ✅保持
G-04  ❌→⚠️ PARTIAL             ✅FIXED                        ✅保持                         ✅保持
G-05  ❌→⚠️ PARTIAL             ⚠️保持                         ⚠️保持                         ⚠️保持
G-06  ❌→❌ BROKEN              ⚠️STUB(todo!)                  ⚠️保持                         ⚠️保持
G-10  ❌→❌ BROKEN              ⚠️DESIGN(委托LLM)             ⚠️保持                         ⚠️保持
G-14  ❌→⚠️ PARTIAL             ⚠️改善(distill)                ⚠️改善(ProjectGroup+Sqlite)    ⚠️保持
G-15  ❌→✅ FIXED               ✅保持                         ✅保持                         ✅保持
────────────────────────────────────────────────────────────────────────────────────────────────────────
净计: 0/9  →  4/3/2           →  6/1/2                       →  6/1/2                       →  6/1/2 (稳定)
```

### 9.3 v2 新发现问题 → v3 状态

| 编号 | v2 问题 | v3 状态 | 证据 |
|---|---|---|---|
| G-16 | `EngineHandle::new_mock()` 回退路径 | ✅ **修复** | `engine.rs` 中 `new_mock()` 已删除；`AppState::new_mock()` 改用 `new_production(temp_dir())` |
| G-17 | `headless.rs:403 run_server` 死代码 | ✅ **修复** | `run_server` 函数已删除 |
| G-18 | `MemoryEngine::distill` trait 默认空 vec | ✅ **修复** | `distill` 改为必需方法；`InMemoryMemoryEngine::distill` 实现启发式蒸馏 |
| G-19 | `AlfredBuilder::build()` 填 Noop | ✅ **修复** | perception/verification 改为 `ok_or(MissingCapability)` 必需注入 |
| G-20 | `UiSink::interact` 推 MessageDelta | ✅ **修复** | `ui_sink.rs:114` 推送 `UiPending { panel }` |
| G-21 | CLI/server 用 NoopPerceptionEngine | ✅ **修复** | `FileBasedPerceptionEngine` 已装配 + Cargo.toml 已加依赖 |
| G-22 | CLI/server 用 NoopVerificationEngine | ✅ **修复** | `DefaultVerificationEngine` 已装配 + Cargo.toml 已加依赖 |

### 9.4 v5 确认的残留问题

| 编号 | 问题 | 证据 | 严重度 | 修复路径 |
|---|---|---|---|---|
| G-06 | `BaseAgent::run` `todo!()` | `agent.rs:182` | 中 | LLM 集成 via caps.provider + AgentLoop |
| G-12 | `LlmPrejudge` `todo!()` | `model.rs:200` | 中 | async `assess_complexity` 重构 |
| G-23 | `decompose_goal` `todo!()` | `commander.rs:302` | 中 | LLM 驱动目标分解 |
| G-24 | `SqliteMemoryEngine` 未接入生产二进制 | `headless.rs:404`/`engine.rs:314` | 中 | 替换 `InMemoryMemoryEngine` |
| **G-25** | **`SqliteSessionStore` 未接入生产二进制**（v5 新发现） | `main.rs:46,49`（`Continue`/`Sessions` = `todo!()`）；`headless.rs` 用 `InMemorySess`；server `session_mgr.rs` 用 `DashMap` | 中 | 接入 `SqliteSessionStore` + 实现 `Continue`/`Sessions` 命令 |
| **G-26** | **CLI `Extensions`/`ImportCc` 为 stub print**（v5 新发现） | `main.rs:54-70` | 低 | 调用 `PluginLoader`/`import_claude_code` |
| G-10 | `SkillTool` 返回文本 | `exec.rs:556-559` | 低 | 设计委托 LLM 执行（可接受） |
| G-05 | MCP 无真实 transport | `mcp.rs` | 低 | 实现 McpClient + stdio/sse transport |

### 9.5 v5 新增脚手架（已实装但未接入 CLI/server）

| 领域 | 改善 | 证据 |
|---|---|---|
| 记忆层级 | 新增 `MemoryLevel::ProjectGroup` 跨项目共享层级 | `alfred-proto/src/memory.rs:62-71`；`SqliteMemoryEngine` 支持 `project_group` 存储/检索（`sqlite.rs:141,150`） |
| SqliteMemoryEngine::distill | 同步实装启发式蒸馏（与 InMemoryMemoryEngine 一致） | `sqlite.rs:796-850` |
| 真实 LLM 黑盒测试 | 12 个真实 LLM 端到端测试 | `tests/real_llm_blackbox_tests.rs`（文件/bash/git/多轮/错误恢复/安全/记忆） |
| 能力评测测试 | 19 个能力评测测试 | `tests/evaluation_suite_tests.rs`（文件/感知/依赖图/搜索/bash/git/多轮/记忆/错误恢复/安全/并行/DAG） |

### 9.6 下一轮修复建议优先级（v5 更新）

**alfred 自身修复**：
1. **P0-a**：接入 `SqliteMemoryEngine` → 替换 `InMemoryMemoryEngine`（G-24）→ 跨重启持久记忆 + KG + `ProjectGroup` 生效
2. **P0-b**：接入 `SqliteSessionStore` + 实现 `Continue`/`Sessions` 命令（G-25）→ 跨重启会话恢复
3. **P0-c**：`BaseAgent::run` 实装 LLM 集成（G-06）→ swarm 编排
4. **P0-d**：`decompose_goal` 实装 LLM 集成（G-23）→ 目标分解
5. **P0-e**：`LlmPrejudge` async 重构（G-12）
6. **P1**：CLI `Extensions`/`ImportCc` 接入 `PluginLoader`/`import_claude_code`（G-26）
7. **P1**：MCP real transport（G-05）
8. **P2**：`SkillTool` 脚本执行（G-10）/ `distill` LLM 驱动

**跨项目能力补齐**（详见 §10.5）：
9. **P0**：Doom-loop 检测 + ZeroGainTracker + 工具错误熔断器（metacodes/forgecode）
10. **P0**：cache_break 检测（metacodes/claude-code）
11. **P0**：Overflow 检测 + 自愈重试（pi）
12. **P1**：stream_prefetch + Compact 策略组合 + ToolSearch + 真实 LSP + 跨进程文件锁

---

## 10. 跨项目深度能力嗅探（v5 新增 — 查漏补缺）

v5 对 claude-code / forgecode / metacodes / pi 进行了**模块级深度嗅探**，发现 30+ 项此前审计遗漏的优秀能力。以下按项目分组，每项标注 alfred 是否有对应。

### 10.1 claude-code — 深度能力

| 能力 | 文件:行 | 工作原理 | alfred |
|---|---|---|---|
| **Prompt-cache 破坏检测 + 取证** | `promptCacheBreakDetection.ts:1-727` | 双阶段：哈希 system prompt/tools/cache_control/betas → 对比 API `cache_read_tokens` 降幅 >5% 且 >2000 token → 生成 unified-diff 文件 + `tengu_prompt_cache_break` 分析事件 | ❌ 仅 model-level flag |
| **Token budget + 收益递减检测** | `tokenBudget.ts:21` + `query/tokenBudget.ts:45` | 从 prompt 解析 `+500k`/`use 2M`；<90% 预算时注入继续指令；≥3 次续写每次 <500 token 则停止 | ❌ |
| **8 层上下文压缩** | `compact/{microCompact,apiMicrocompact,sessionMemoryCompact,autoCompact}.ts` + `contextCollapse/` | cached-microcompact（cache-editing API 不破坏缓存前缀）→ time-based → API native → session-memory → auto-LLM → reactive → context-collapse → history-snip | ❌（G-11 open） |
| **ToolSearch 延迟工具加载** | `ToolSearchTool.ts:1-471` | `defer_loading:true` 工具发送最小 schema；模型按需 ToolSearch 加载；关键词评分（名称 10pt / searchHint 4pt / desc 2pt） | ❌ |
| **工具生命周期** | `Tool.ts:362-695` | `validateInput`→`checkPermissions`→`call`；`isConcurrencySafe`/`isDestructive`/`interruptBehavior`/`maxResultSizeChars`（大结果落盘）/`strict` schema | ⚠️ 部分（G-08） |
| **AutoDream 跨会话记忆整合** | `autoDream.ts:1-70` | 后台 forked 子代理，跨 session 整合记忆（满足时间/数量/锁条件时触发） | ❌ |
| **后台会话 + UDS 消息** | `concurrentSessions.ts:18-90` + `BG_SESSIONS`/`UDS_INBOX` | PID 文件注册所有 session；UDS socket 跨 session 通信；`claude --bg` tmux 后台化 | ❌ |
| **Unicode 隐藏字符攻击防护** | `sanitization.ts:1-91` | NFKC 归一化 + 迭代剥离 `\p{Cf}\p{Co}\p{Cn}` + 零宽/方向格式化/BOM/private-use | ❌ |
| **客户端密钥扫描器** | `secretScanner.ts:1-70` | gitleaks 规则（AWS/GCP/Azure/GitHub-PAT/Anthropic keys），team-memory 上传前扫描 | ❌ |
| **OpenTelemetry 全栈** | `instrumentation.ts:1-120` | OTLP/Console traces/metrics/logs；Perfetto trace + BigQuery metrics；session tracing spans | ❌ |
| **GrowthBook 288 flag** | `growthbook.ts`（1155 行） | 远程 eval + 磁盘缓存 + 6h 刷新 + env override + Statsig 迁移 | ❌ |
| **插件市场** | `plugins/`（~40 文件） | marketplace manager（URL/GitHub/npm/local）；dependency resolver；autoupdate；blocklist；mcpb handler | ❌ |
| **IDE Bridge（JWT 主动刷新）** | `bridge/jwtUtils.ts:1-256` | 5min 前刷新 + generation counter 防竞态 + 失败计数上限 3 + 30min 跟进 | ❌ |
| **autocompact 熔断器** | `autoCompact.ts:70` | 连续 3 次失败停止重试（BQ: 1279 sessions 50+ 失败浪费 250K API calls/day） | ❌ |
| **持久重试 + 心跳** | `withRetry.ts:170-517` | 429/529 无限重试 + 5min backoff cap + 6h reset cap + 30s chunked heartbeat | ⚠️ 部分 |
| **Vim 引擎 + 语音 STT** | `vim/`（motions/operators/textObjects）+ `voice/` | 完整模态编辑器 + voice_stream STT（claude.ai OAuth） | ❌ |

### 10.2 forgecode — 深度能力

| 能力 | 文件:行 | 工作原理 | alfred |
|---|---|---|---|
| **Doom-loop 后缀模式检测** | `hooks/doom_loop.rs:25-250` | 提取 `(tool, args)` 签名序列 → 后缀重复检测（连续相同 ≥3 或重复序列 `[A,B,C]×3`）→ 注入 `<system_reminder>` | ❌ |
| **远程图 gRPC 协议** | `forge_repo/proto/forge.proto` | 14 RPC；Node/Relation 类型；Query 支持 prompt/max_distance/top_k/kinds/relevance_query/starts_with | ⚠️ 本地 KG stub |
| **语义搜索（向量）** | `context_engine.rs:191-275` | gRPC → 服务端 embedding + 向量检索 → FileChunk 结果（distance + relevance 双分） | ❌ |
| **搜索去重** | `search_dedup.rs:80` | 批量查询结果去重：每节点仅出现在最佳分数的查询中 | ❌ |
| **DataGenerationApp** | `data_gen.rs:83-167` | JSONL 批处理 → 每行 LLM 调用（schema 作 tool 定义）→ 结构化输出流 | ❌ |
| **Agent 角色分工** | `agents/{sage,muse,forge}.md` | sage（4 只读工具）/muse（plan+sage 子代理）/forge（15 工具+todo） | ⚠️ 程序化角色 |
| **Compact 策略组合** | `compact/strategy.rs:5-16` | `Evict(f64)`/`Retain(n)`/`Min`/`Max` 组合；tool-call 原子性保护（不切断 call/result 对） | ⚠️ boundary-move |
| **会话 SQLite 持久化** | `conversation_repo.rs` | Diesel ORM + `ON CONFLICT DO UPDATE` upsert + metrics JSON + 跨 workspace 隔离 | ⚠️ SqliteMemoryEngine（未接入） |
| **git worktree 隔离** | `sandbox.rs:20-139` | shell-out `git worktree`；幂等复用；分支检出 | ❌ |
| **CI 生成器** | `forge_ci/` | 7 个 GitHub Actions workflow 生成器（CI/autofix/bounty/stale/release/labels） | ❌ |
| **错误分类 + 重试** | `error.rs:14-114` + `retry.rs` | 20+ typed variant（`Retryable`/`Refusal`/`EmptyCompletion`）；backon 指数退避 + 抖动 | ⚠️ 部分 |
| **PostHog 遥测** | `forge_tracker/src/log.rs` | JSON 格式 + 双写（PostHog / 滚动日志文件）+ async dispatch | ❌ |
| **JSON 修复** | `forge_json_repair/` | 修复 LLM 输出的截断/畸形 JSON（tool call args） | ❌ |
| **Markdown 流式渲染** | `forge_markdown_stream/` | 边流式边渲染 markdown | ❌ |

### 10.3 metacodes — 深度能力

| 能力 | 文件:行 | 工作原理 | alfred |
|---|---|---|---|
| **TinyQL Cypher 编译器** | `lib/tinykg/src/ql/`（8 阶段） | lexer→parser→ast→typecheck→planner→optimizer→executor；支持 `MATCH (v:T)-[:r*1..3]->(v:T) WHERE ... RETURN path()/reachable()/context()/score()` + BM25 text search | ❌ |
| **TinyKG 存储引擎** | `lib/tinykg/src/storage.zig` | 分段 append-only + manifest + tombstone GC + RLE 边索引 + 进程租约 + compaction tier | ❌ |
| **TinyKG schema 层** | `lib/tinykg/src/schema.zig:87-317` | 多继承（≤4 parents, depth ≤8）+ endpoint_rule + property metadata（`agent_fillable`/`indexed`/`searchable`） | ❌ |
| **AutoMem markdown→KG 自动同步** | `src/kg/autosync.zig:31-68` | Write/Edit 后自动将 memdir/*.md stable upsert 到 KG（路径哈希做稳定 key） | ❌ |
| **kg_plan_commit** | `src/kg/plan_commit.zig:36-76` | 批准的 plan → 持久化任务 DAG（`createChildTask` + `addEdge("depends_on")`），崩溃安全 | ⚠️ StoredDag stub |
| **scoped_recall 相关性门控** | `src/kg/scoped_recall.zig:33-86` | BM25 top-3 + 绝对 floor 3.0 + 相对衰减 ≥top×0.5 → 0-3 命注入 `<system-reminder>` | ❌ |
| **跨进程文件锁** | `src/swarm/file_lock.zig:33-129` | `O_CREAT\|O_EXCL` + pid+timestamp + 两阶段 rename steal（stale 检测 10s） | ⚠️ 内存 DashMap |
| **AgentCore C ABI** | `src/agentcore/abi_v1.zig:484-506` | runtime→session→run lifecycle；host tool callback + UI callback；poison facade 防 retry 歧义 | ❌ |
| **UDS + NDJSON 传输** | `src/daemon/uds.zig:1-17` | Unix domain socket + NDJSON（`list`/`message`/`interrupt`/`attach` 流式 journal 回放）；0600 权限 | ❌ HTTP only |
| **Recorder 磁带录制/回放** | `src/core/recorder.zig:1-12` | `--record <dir>` 录制 API request+SSE → `req-NNN.json`/`sse-NNN.txt` → 回放确定性 e2e | ❌ |
| **stream_prefetch 流式预取** | `src/core/stream_prefetch.zig:1-16` | 只读工具（Read/Grep/Glob）在 `tool_use_start` 即开始执行，不等流结束 | ❌ |
| **macOS Seatbelt 沙箱** | `src/sandbox/exec.zig:1-12` | `sandbox-exec -f <profile> /bin/bash -c`；排除命令列表；worktree 感知 | ❌ pattern-only |
| **真实 LSP** | `src/lsp/service.zig:53-80` | 多客户端管理 + delta diagnostics（pre-write baseline → post-write delta）+ documentSymbol + idle-reaper（30s/10min） | ❌ tree-sitter only |
| **ZeroGainTracker 循环检测** | `src/core/agent_loop.zig:88-114` | sig_hash(tool+input) → result_hash；相同 sig+相同结果 ≥3 → `.tool_loop` stop | ❌ |
| **工具错误熔断器** | `src/core/agent_loop.zig:486-493` | 同轮全错误 + 同签名 → 计数；连续 MAX_SAME_TOOL_ERROR → 熔断 | ❌ |
| **cache_break 检测** | `src/core/cache_break.zig:14-53` | cache_read delta + system/tools/model 指纹（Wyhash）；>5% 且 >2000 token → 日志原因 | ❌ |
| **Cron registry** | `src/core/cron_registry.zig` | session 范围定时 prompt 调度 | ❌ |
| **语法高亮** | `src/highlight/` | 行级 span + group（keyword/string/comment/number/function/type）→ TUI diff 着色 | ❌ |
| **Skills 5 级层次 + 工具池硬过滤** | `src/skills/`+`tool_pool_filter.zig` | enterprise→personal→project-chain→plugin；disallowed 移除 + allowed 交集（模型不可见被过滤工具） | ⚠️ 简单 extensions |

### 10.4 pi — 深度能力

| 能力 | 文件:行 | 工作原理 | alfred |
|---|---|---|---|
| **会话树（append-only DAG）** | `session-manager.ts:46-153` | 每条目 id+parentId；branch=移动 leaf 指针；compaction 沿 root→leaf 路径生效；`createBranchedSession` 提取单路径到新文件 | ❌ placeholder |
| **~30 个扩展 hook** | `extensions/types.ts:1023-1218` | session 生命周期（cancelable）/agent/streaming/tools/input/model/discovery；`session_before_compact` 可 cancel 或 replace 结果；`tool_call` 可 mutate args | ⚠️ trait + Noop |
| **Radius 云存在 + 多实例** | `supervisor.ts`+`radius.ts` | 进程管理 + 心跳（指数退避+抖动）+ 3 次 404 后自动重新注册 + 崩溃恢复（标记 stopped） | ⚠️ swarm scaffold |
| **3 层沙箱** | `examples/extensions/{sandbox,gondolin}/` | OS sandbox-exec/bubblewrap + Gondolin QEMU micro-VM + 可插拔 BashOperations 接口 | ⚠️ pattern-only |
| **ProxyMessageEventStream** | `proxy.ts:20-31` | 服务端剥离 partial → 带宽优化 → 客户端增量重建 AssistantMessage | ❌ |
| **Turn-aware 压缩** | `compaction.ts:308-376` | 不在 toolResult 处切；findTurnStartIndex 找用户消息；文件操作追踪跨压缩保留 | ❌ |
| **Overflow 检测 + 自愈** | `overflow.ts:37-116` | 25+ provider 模式；silent-overflow 检测（z.ai 接受溢出返回成功 / Xiaomi 截断返回 length+0 输出）→ compact → 自动重试 | ❌ |
| **重试分类** | `retry.ts:7-86` | 非重试（quota/billing）vs 可重试（429/500/timeout/stream ended）；provider 特定模式 | ❌ |
| **SQLite 物化视图** | `sqlite/001_initial.sql`+`session-materialized.ts` | session_entries + branch_entries + materialized 预计算投影（O(1) 查询） | ❌ |
| **40+ LLM provider** | `providers/` | Anthropic/OpenAI/Bedrock/Google/xAI/Groq/Cerebras/DeepSeek/OpenRouter + 本地（Ollama/LM Studio）+ 中国（Kimi/MiniMax/Qwen/Xiaomi/z.ai 4 regions） | ❌ |
| **OAuth 5 provider** | `auth/oauth/` | Anthropic/GitHub Copilot/OpenAI Codex/Radius/xAI + PKCE + device-code + refresh | ❌ |
| **Package manager** | `package-manager.ts`（82KB） | npm/git 扩展安装 + 更新检查 + 离线模式 + `.gitignore` 遍历 | ❌ |
| **HTML 导出 + Gist 分享** | `export-html/` | 主题化 HTML（ANSI→HTML + 语法高亮 + 模板 76KB）；`/share` GitHub gist | ❌ |
| **完整 TUI** | `tui/`（58KB tui.ts + 79KB editor.ts） | 原生 C 模块（darwin-modifiers / win32-console）；自建终端 UI 框架；emacs kill ring；inline 图片（iTerm2/Kitty/Sixel） | ❌ |
| **44 个 keybinding** | `keybindings.ts:13-56` | interrupt/clear/thinking cycle/model cycle/tools expand/session tree/fork/resume/tree filter 等；用户可配置 | ❌ |
| **File mutation queue** | `file-mutation-queue.ts` | 按路径序列化文件修改工具调用（防竞态） | ❌ |

### 10.5 跨项目遗漏能力对 alfred 的启示

上述 30+ 项遗漏能力中，对 alfred **最相关且应优先补齐**的：

| 优先级 | 能力 | 来源项目 | alfred gap |
|---|---|---|---|
| **P0** | Doom-loop 检测（后缀模式 + ZeroGainTracker） | metacodes + forgecode | 无任何循环检测 |
| **P0** | cache_break 检测 | metacodes + claude-code | 仅 model-level flag |
| **P0** | 工具错误熔断器 | metacodes | 无 |
| **P0** | Overflow 检测 + 自愈重试 | pi（25+ provider 模式） | 无 |
| **P1** | stream_prefetch（流式预取执行） | metacodes | 无 |
| **P1** | Compact 策略组合 + tool-call 原子性 | forgecode + claude-code | boundary-move only |
| **P1** | ToolSearch 延迟加载 | claude-code | 无 |
| **P1** | 真实 LSP（delta diagnostics） | metacodes | tree-sitter only |
| **P1** | 跨进程文件锁（swarm 租约） | metacodes | 内存 DashMap only |
| **P2** | TinyQL Cypher 编译器 | metacodes | HashMap query stub |
| **P2** | Unicode 隐藏字符攻击防护 | claude-code | 无 |
| **P2** | 客户端密钥扫描器 | claude-code | 无 |
| **P2** | JSON 修复（LLM 输出） | forgecode | 无 |
| **P2** | 会话树（append-only DAG） | pi | placeholder |
| **P2** | 插件市场 + cc 导入器 | claude-code + forgecode | stub |

---

## 附录 A：关键文件索引

### alfred
- 循环：`crates/alfred-core/src/agent_loop.rs`
- 记忆：`crates/alfred-memory/`
- 感知：`crates/alfred-perception/`（ast.rs, callgraph.rs, deps.rs）
- Swarm：`crates/alfred-swarm/`
- 验证：`crates/alfred-verification/`
- 权限：`crates/alfred-permission/`
- 沙箱：`crates/alfred-sandbox/`
- 审计：`docs/SELF_AUDIT_2026-07-29.md` + `docs/SELF_AUDIT_v3.md`

### metacodes
- 循环：`src/core/agent_loop.zig`
- KG：`src/kg/`（kg_client, kg_autosync, kg_plan_commit, kg_tools）
- LSP：`src/lsp/`
- Swarm：`src/swarm/`
- MCP：`src/mcp/`
- AgentCore ABI：`src/agentcore/abi_v1.zig`
- Daemon：`src/daemon/`

### claude-code
- 循环：`src/query.ts`
- 记忆：`src/utils/memory/`
- 子代理：`src/tools/AgentTool/`
- Swarm：`src/tools/TeamCreateTool/` + `TEAMMEM`
- 模式切换：`BASH_CLASSIFIER` + `TRANSCRIPT_CLASSIFIER`
- 定时：`PROACTIVE` + `KAIROS` + `SleepTool`
- Bridge：`src/bridge/`

### forgecode
- 循环：`crates/forge_app/src/orch.rs`
- 远程图：`crates/forge_domain/src/`（NodeData, Relation）
- 语义搜索：`crates/forge_repo/src/`（WorkspaceIndexRepository）
- 子代理：`crates/forge_domain/src/agent/`（forge/sage/muse）
- 权限：`crates/forge_domain/src/policies/`
- Doom-loop：hooks

### pi
- 循环：`packages/agent/src/agent-loop.ts` + `AgentHarness`
- 会话树：`packages/coding-agent/src/session-manager/`
- 扩展：`packages/coding-agent/src/core/extensions/`
- 多实例：`packages/server/src/radius.ts` + `supervisor.ts`
- 沙箱：扩展 `examples/extensions/sandbox/`

---

*报告结束。数据基于 2026-07-29 源码快照静态分析。v2~v4 基于 alfred 修复轮 1~3 后逐项重新审计。v5 基于 alfred 修复轮 4 后重新审计（脚手架轮：session suspend/resume + 配置引擎 + 插件加载器，均未接入 CLI/server）+ 全项目深度能力嗅探（claude-code/forgecode/metacodes/pi 模块级查漏补缺，新增 §10 共 30+ 项遗漏能力）+ 修正 v4 文档中 SqliteSessionStore "已装配" 的不准确声明。v6 基于"彻底修复完毕"声称的谎言检测——逐模块验证发现 12 项偷懒/简化/未接入实现，详见 §11。*

---

## 11. "彻底修复完毕"谎言检测（v6 新增）

alfred 声称"彻底修复完毕所有缺失或简单实现功能"，但逐模块源码核验发现**12 项偷懒/简化/未接入实现**。以下每项均有 file:line 证据，并与 claude-code/metacodes/forgecode/pi 的对应实现深度对比。

### 11.1 谎言总表

| # | 声称 | 实际状态 | 证据 | 对比项目深度 |
|---|---|---|---|---|
| **L-01** | MCP "完整实装" | **StdioMcpRegistry 实装但未接入** CLI/server；HTTP/WebSocket transport 返回 `"not yet implemented"` | `mcp_stdio.rs:178-183`（HTTP/WS Err）；`headless.rs:407`+`engine.rs:317` 用 `EmptyMcpRegistry` | metacodes/claude-code 接入真实 MCP |
| **L-02** | 配置引擎 "完整实装" | **DefaultConfigEngine 实装但未接入** CLI/server | `headless.rs`/`engine.rs`/`main.rs` 无 `DefaultConfigEngine`/`alfred_config` 引用 | forgecode 配置引擎接入 |
| **L-03** | 插件加载器 "完整实装" | **PluginLoader 实装但 CLI Extensions/ImportCc 为 stub print** | `main.rs:54-70`（`println!` only，未调用 `PluginLoader`/`import_claude_code`） | pi/claude-code 插件系统接入 |
| **L-04** | 会话持久化 "已修复" | **SqliteSessionStore 从未接入生产**；`Continue`/`Sessions` = `todo!()` | `main.rs:46,49`（`todo!()`）；`headless.rs:389`（`InMemorySess`） | 全部项目均有持久化 |
| **L-05** | 权限 scope 精细化 | **所有工具权限请求硬编码 `PermissionScope::Exec`** | `agent_loop.rs:850,875`（`scope: PermissionScope::Exec`，不区分 Read/Write/Net/Mcp） | forgecode 4 种 scope；metacodes 3 种 category |
| **L-06** | 风险评估 "完整" | **所有权限请求硬编码 `RiskLevel::Medium`** | `agent_loop.rs:878`（`risk_level: RiskLevel::Medium`，不根据工具/参数动态评估） | claude-code `dangerousCmdlets`+`bashClassifier`；pi 分级 |
| **L-07** | Plan 模式 "完整实装" | **PlanGate 工具可切换模式，但 agent_loop 不读取模式**——Plan 模式无只读工具过滤/plan-mode 提示注入 | `agent_loop.rs` 无 `Plan`/`plan_mode`/`tool_filter` 引用（`build_and_stream` 不检查 `session.mode()`） | metacodes plan-mode addendum + tool_pool_filter；pi plan-mode 扩展禁用写工具 |
| **L-08** | Sandbox "完整实装" | **pattern-matching only，无 OS 级隔离** | `alfred-sandbox/src/lib.rs`（glob+regex 匹配；无 sandbox-exec/bubblewrap/seatbelt/landlock/seccomp） | metacodes macOS Seatbelt；pi 3 层（OS+QEMU+ops） |
| **L-09** | LSP "通过 tree-sitter 提供" | **无真实 LSP**；`lib.rs:4` 注释"LSP 状态始终为 Unavailable"；diagnostics 仅 tree-sitter ERROR 节点（无 WARNING/HINT/全语言） | `perception/src/lib.rs:4`；`engine.rs:370-372`（`lsp_status() → Unavailable`） | metacodes 真实 LSP delta diagnostics |
| **L-10** | 上下文溢出处理 | **`is_network` 错误误判为"上下文溢出"**——注释说"context overflow, forcing compact"但条件是 `NetworkFailure`，非 `ContextOverflow` | `agent_loop.rs:195-199`（`is_network` → "context overflow" log） | pi 25+ provider overflow 模式分类；forgecode typed errors |
| **L-11** | Usage 追踪 | **NullUsageSink 硬编码**——不追踪 token/cost | `agent_loop.rs:574`（`Arc::new(NullUsageSink)`）；`error.rs:14-19`（丢弃所有 usage） | claude-code cost-tracker per-model+per-speed；metacodes UsageTotals |
| **L-12** | WebSearch/WebFetch 工具 | **返回 `Err("not implemented")`** | `meta.rs:299`（`"WebSearch not implemented"`）；`meta.rs:361`（`"WebFetch not implemented"`） | claude-code 真实 web search/fetch；pi 扩展可注入 |

### 11.2 关键谎言详细分析

**L-05 权限 scope 硬编码** — 最严重的偷懒行为：

```
// agent_loop.rs:847-853 — 每个工具的权限请求
let perm_req = alfred_proto::PermissionRequest {
    tool_name: tc.name.clone(),
    scope: alfred_proto::PermissionScope::Exec,  // ← 硬编码！
    target: tc.name.clone(),                     // ← target = 工具名，非实际路径/命令
    input: tc.input.clone(),
};
```

`PermissionScope` 枚举有 5 种（`Read`/`Write`/`Exec`/`Net`/`Mcp`），但 agent_loop **对所有工具一律用 `Exec`**。这意味着：
- `ReadTool` 的权限请求 scope 是 `Exec`（应该 `Read`）
- `WriteTool` 的权限请求 scope 是 `Exec`（应该 `Write`）
- `GrepTool` 的权限请求 target 是 `"Grep"`（应该是搜索路径/pattern）
- 无法区分读/写/网络/MCP 权限粒度

**对比**：forgecode `PolicyEngine` 按 `Write{path,cwd}`/`Read{path}`/`Execute{command}`/`Fetch{url}` 精确分类；metacodes `ToolCategory` + `RiskLevel` 按工具类型和操作内容分类。

---

**L-07 Plan 模式空壳** — PlanGate 工具切换了 `SessionMode::Plan`，但 agent_loop 完全忽略：

```rust
// agent_loop.rs build_and_stream() — 不检查 session.mode()
// 无 plan-mode 工具过滤（应禁用 Write/Edit/Bash）
// 无 plan-mode 系统提示注入
// 无 plan-mode 只读约束
```

`PlanGateTool::call()` 设置 `session.set_mode(Plan{..})`，但 `build_and_stream()` 的 `tool_defs = self.tools.list()` **始终列出全部工具**——Plan 模式下模型仍可调用 Write/Bash/Edit。

**对比**：metacodes `tool_pool_filter.zig` 在 Plan 模式下移除写工具（模型不可见）；pi plan-mode 扩展禁用 edit/write + allowlist bash 命令；claude-code plan mode 限制工具集。

---

**L-10 上下文溢出错误分类错误**：

```rust
// agent_loop.rs:195-199
let is_network = matches!(e, ...ProviderError::NetworkFailure(_)...);

if is_network && self.retry_count <= max_retries {
    // 上下文溢出 → 强制 compact 后重试     ← 注释声称 "context overflow"
    tracing::warn!(..., "context overflow, forcing compact");
```

代码注释声称处理"context overflow"，但条件检查的是 `NetworkFailure`——网络故障和上下文溢出是不同的错误类型。缺少 `ContextOverflow`/`PromptTooLong` 错误分类。

**对比**：pi `overflow.ts` 有 25+ provider 特定模式分类（Anthropic/OpenAI/Bedrock/z.ai silent-overflow 等）；forgecode `error.rs` 有 `EmptyCompletion`/`Refusal` 等 20+ typed variant。

---

**L-11 NullUsageSink** — 不追踪 token 成本：

```rust
// agent_loop.rs:574
usage_sink: Arc::new(crate::error::NullUsageSink),  // ← 硬编码 null
```

`NullUsageSink::report()` 丢弃所有 usage 数据（`error.rs:18`）。`CostBudgetGuard` 的 `accumulated_usd` 始终为 0，成本预算 fuse 永远不会触发。

**对比**：claude-code `cost-tracker.ts` 按 model+speed 累积 USD+tokens，持久化到 project config；metacodes `usage.zig` 有完整 `UsageTotals`。

### 11.3 已诚实标注但功能性为空的实现

以下实现虽然是"诚实的 `todo!()`/`Noop`"（不违反 CLAUDE.md §1.1），但功能上**完全空**，与"彻底修复完毕"声称矛盾：

| 实现 | 文件:行 | 语义 | 功能状态 |
|---|---|---|---|
| `BaseAgent::run` | `agent.rs:182` | `todo!()` | ❌ swarm 编排不可用 |
| `decompose_goal` | `commander.rs:302` | `todo!()` | ❌ 目标分解不可用 |
| `LlmPrejudge` | `model.rs:200` | `todo!()` | ❌ 复杂度预判不可用 |
| `NoopUiSink` | `ui.rs:44-52` | emit 丢弃 / interact 返回 Cancel | ⚠️ 生产代码中 `Capabilities::builder` 默认填此（`capability.rs:83`） |
| `NoopPerceptionEngine` | `perception.rs:169` | 全部返回空 | ⚠️ 仅 test_support.rs 使用（生产已装配 FileBasedPerceptionEngine） |
| `NoopVerificationEngine` | `verification.rs:42` | 返回 Inconclusive | ⚠️ 仅 test_support.rs 使用（生产已装配 DefaultVerificationEngine） |
| `WebSearchTool` | `meta.rs:299` | `Err("not implemented")` | ❌ 不可用 |
| `WebFetchTool` | `meta.rs:361` | `Err("not implemented")` | ❌ 不可用 |
| MCP HTTP/WebSocket | `mcp_stdio.rs:178-183` | `Err("not yet implemented")` | ❌ 仅 stdio 可用 |

### 11.4 结论

alfred 声称"彻底修复完毕所有缺失或简单实现功能"是**不准确的**。实际状态：
- **核心 loop**（stream/retry/fuse/tool-dispatch/compaction）：**实装且装配** ✅（但权限 scope 硬编码、usage 不追踪、overflow 分类错误）
- **安全链路**（permission/sandbox）：**实装但简化** ⚠️（scope 全 Exec、risk 全 Medium、sandbox 仅 pattern 匹配无 OS 隔离）
- **智能链路**（perception/verification/memory/agent-tool）：**实装且装配** ✅（但 LSP 不可用、Sqlite 持久化未接入）
- **编排链路**（swarm/plan-mode/config/plugin/MCP-transport）：**实装但未接入或空壳** ❌（swarm todo!、plan-mode 无效果、config/plugin 未接入 CLI/server、MCP 仅 stdio 且未接入生产）
- **工作模式**（plan/edit/swarm/auto/restricted）：**仅 Plan 枚举存在** ❌（agent_loop 不读取模式、无 accept-edits/auto/restricted 模式）

**最严重的 3 项偷懒**：L-05（权限 scope 硬编码 Exec）、L-07（Plan 模式空壳——切换了但不读取）、L-11（NullUsageSink 硬编码——成本预算 fuse 永不触发）。