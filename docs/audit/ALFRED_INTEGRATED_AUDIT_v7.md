# 五款 Agent 产品综合审查报告

> **对比对象**：alfred · metacodes · forgecode · pi · claude-code
> **生成日期**：2026-07-30（v7，整合版）
> **alfred 目标**：博取众长，集成各项目优点、规避不足
> **审查重点**：alfred 是否达成"博采众长"目标；缺少什么；何处薄弱；何处实现错误
> **方法**：源码静态分析（explorer agent 深度遍历 + v6 谎言检测延续核验）
> **数据基线**：alfred HEAD `6de92aa`（2026-07-30）；其余四项目 2026-07-29 快照
> **整合来源**：本报告整合 `AGENT_PRODUCT_COMPARISON.md`（四项目设计对比）+ `AGENT_KERNEL_COMPARISON.md`（v6 内核对比 + 谎言检测）+ 本次 alfred HEAD 重新核验
> **测试基线**：alfred ~414 个测试函数（grep `#[test]`/`#[tokio::test]`：crates ~290 + tests/ ~115 + benches/ ~9）

---

## 0. 执行摘要（TL;DR）

**alfred 的"博采众长"目标达成度评估：约 55%。**

alfred 在**架构骨架**层面确实集成了五项目的多数关键能力（AgentLoop 状态机、4 熔断器、并行/串行工具调度、KG 记忆、tree-sitter 感知、验证引擎、权限引擎、沙箱引擎、多租户、事件溯源、Swarm 三角色、Plan 模式枚举、配置引擎、插件加载器），是五项目中**架构覆盖面最广**的设计。但在**装配与实现深度**层面存在系统性问题：

- **3 项最严重的实现错误**（v6 L-05/L-07/L-11 仍未修复）：权限 scope 全硬编码 `Exec`、Plan 模式切换了但不读取、`NullUsageSink` 硬编码致成本预算 fuse 永不触发。
- **大量"实装但未接入"的死代码**：`StdioMcpRegistry`/`SqliteMemoryEngine`/`SqliteSessionStore`/`DefaultConfigEngine`/`PluginLoader`/`WebSearchTool`/`WebFetchTool`/`SkillTool` 全部有真实实现，但 CLI/server 入口均不调用——这是 alfred 最突出的反模式。
- **4 项诚实 `todo!()` 阻塞核心功能**：Swarm（`BaseAgent::run`/`decompose_goal`）、`LlmPrejudge`。
- **相比四参考项目的硬能力缺口**：仅 1 个 Provider（Anthropic）、无 OS 级沙箱、无真实 LSP、无 Hooks 外部配置、无定时自动化、无 IDE bridge、无会话分支树、无 Doom-loop 后缀检测（仅有 ZeroGain）、无 cache_break 检测、无 stream_prefetch、无 ToolSearch、无 Unicode 攻击防护、无 JSON 修复。

**v6 → v7（本次）变迁**：alfred 在 v6 审计后有一次"comprehensive audit-driven upgrade"提交（`3e5527f`），但**仅修复了 16 项中的 2 项**（L-12 WebSearch/WebFetch 实装），新增 5 级压缩器 + ZeroGainTracker，**12 项核心问题保持不变**。该提交主要新增测试与脚手架，未触及生产装配断裂。

---

## 1. 五项目定位与 alfred 的"集大成"坐标

| 维度 | alfred | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|---|
| 语言 | Rust（15 crates） | Zig（单二进制 ~588K） | Rust（25 crates） | TS（6 packages） | TS/Bun（~1900 文件） |
| 定位 | 多租户 Agent 平台内核（集大成目标） | CC 精密复刻 + KG 内核 | 可扩展 Coding Agent + 服务端 | 自扩展 Harness（扩展即产品） | 商业旗舰 CLI |
| 扩展范式 | trait + plugin.toml + cc 导入（未接入） | MCP + Skills + Agents + 5-hooks + C ABI | MCP + Skills + Commands + Agents + 自定义 Provider | **ExtensionAPI（最强运行时扩展）** | MCP + Skills + Subagents + 27 hooks + Marketplace |
| 内置工具数 | 15（生产注册 9，其余死代码） | **~41**（最丰富） | 16 | **7**（最精简） | ~30 |
| Provider 数 | **1**（仅 Anthropic） | 3 | **40+** | **37** | 仅 Anthropic 系（3 部署） |
| 权限模式 | 1（plan 枚举存在但不读取） | 6 | restricted 开关 | 0（无内置） | 5 + auto/bubble |
| 沙箱 | pattern-only（无 OS 隔离） | macOS Seatbelt | git worktree | 扩展（OS+QEMU） | SandboxManager（网络+FS） |
| Hooks | 内部 trait（无外部配置） | 5 事件 | 6 生命周期 | 30+（扩展事件） | **27+**（4 类型） |
| 记忆 | 3 通道+KG（InMemory 装配，Sqlite 死代码） | CLAUDE.md+memdir+**TinyKG** | 远程语义搜索 | 会话树（无跨会话） | memdir+**auto-dream** |
| 子代理/Swarm | 结构 + 4 `todo!()` | Task/TaskBatch/Swarm teammate | Task + 3 内置 agent | 无（扩展） | Agent+Team+Coordinator |
| MCP | Empty（Stdio 死代码） | stdio + elicitation | stdio+HTTP+OAuth | 明确不做 | 全协议栈 |
| 独有优势 | 架构覆盖最广 + 多租户 + 验证引擎（确定性否决+LLM judge）+ 事件溯源 | TinyKG + LSP CodeMap + C ABI + Cron + Daemon/Web | 40+ Provider + 服务端语义搜索 + CI 生成 + 数据生成 | 自扩展 API + 会话分支树 + IPC supervisor | Marketplace + auto-dream + Cron/Remote + IDE bridge + 1M 上下文 + AI 分类器 |

**alfred 的集大成坐标**：架构层面确实是五者交集的超集（除 Provider 数、OS 沙箱、外部 Hooks、定时自动化、IDE bridge 外几乎全覆盖），但实现层面是"广而薄"——大量骨架未接通生产路径。

---

## 2. 能力对比总表（alfred 集成度核查）

下表标注 alfred 对每个参考项目核心优势的**集成状态**：✅已集成并装配 / ⚠️实装未装配（死代码）/ ⚠️简化或部分 / ❌缺失 / ❌实现错误。

### 2.1 来自 metacodes 的能力（KG + LSP + Swarm + Cron + ABI）

| metacodes 能力 | alfred 集成状态 | 证据 / 差距 |
|---|---|---|
| TinyKG 知识图谱（BM25 + Cypher） | ⚠️ 简化 | alfred 有 KG（Entity/Relation + token 评分），但**无 Cypher 查询语言**（HashMap query stub）、无 BM25、无 tinykg 存储引擎（分段 append-only + tombstone GC） |
| AutoMem markdown→KG 自动同步 | ❌ 缺失 | alfred `distill` 是关键词启发式（非 Write/Edit 触发的稳定 upsert） |
| kg_plan_commit（plan→DAG） | ⚠️ 部分 | alfred 有 `task_commit_dag`/`task_frontier`，但 plan 模式本身空壳（L-07） |
| scoped_recall 相关性门控 | ❌ 缺失 | alfred recall 无绝对 floor + 相对衰减门控 |
| 跨进程文件锁（swarm 租约） | ❌ 缺失 | alfred 用内存 DashMap |
| 真实 LSP（delta diagnostics + documentSymbol） | ❌ 缺失 | alfred 仅 tree-sitter；`lsp_status()` 返回 `Ready` 但注释承认无 LSP server（L-09，误导性） |
| CodeMap/FindSymbol 工具 | ❌ 缺失 | 无对应工具 |
| macOS Seatbelt 沙箱 | ❌ 缺失 | alfred sandbox 仅 pattern 匹配（L-08） |
| ZeroGainTracker 循环检测 | ✅ 已集成 | `agent_loop.rs` `ZeroGainTracker`（v7 新增） |
| 工具错误熔断器（MAX_SAME_TOOL_ERROR） | ⚠️ 部分 | `SameToolErrorTracker` per-tool，非全局熔断 |
| cache_break 检测 | ❌ 缺失 | 仅 set cache_control 断点，无 miss 检测 |
| stream_prefetch（流式预取） | ❌ 缺失 | |
| Cron 定时调度 | ❌ 缺失 | |
| AgentCore C ABI | ❌ 缺失 | alfred 有 `alfred-sdk`（facade），无 C ABI vtable |
| Daemon/Web + UDS NDJSON | ⚠️ 部分 | alfred 有 axum HTTP/SSE server，无 UDS/NDJSON/Web 前端 |
| Recorder 磁带录制/回放 | ❌ 缺失 | |
| Skills 5 级层次 + 工具池硬过滤 | ⚠️ 简化 | alfred 有 `.alfred/skills`/`.claude/skills`/`skills/` 三路径，但无 enterprise 层、无 allowed/disallowed 硬过滤 |
| 5 个外部 Hooks（PreToolUse 等） | ❌ 缺失 | alfred Hooks 是内部 trait，无外部 command/prompt 配置 |
| 6 权限模式 | ❌ 缺失 | alfred 仅 plan 枚举（且不读取，L-07） |

### 2.2 来自 forgecode 的能力（Provider 生态 + 服务端搜索 + CI）

| forgecode 能力 | alfred 集成状态 | 证据 / 差距 |
|---|---|---|
| 40+ 声明式 Provider | ❌ 缺失 | alfred 仅 1 个 `AnthropicProvider`；`refresh_from_provider` 框架存在但生产只注册 1 模型 |
| 自定义 Provider 内联配置 | ❌ 缺失 | |
| 远程语义搜索（向量） | ❌ 缺失 | alfred KG 是本地图，无 embedding 向量检索 |
| Doom-loop 后缀模式检测 | ⚠️ 部分 | alfred 有 ZeroGainTracker（结果哈希），无后缀序列模式检测（连续 [A,B,C]×3） |
| Compact 策略组合（Evict/Retain/Min/Max + tool-call 原子性） | ⚠️ 简化 | alfred 5 级压缩（L2-L5 escalation），但无 tool-call 原子性保护（不防切断 call/result 对） |
| 会话 SQLite 持久化（Diesel upsert） | ⚠️ 死代码 | `SqliteSessionStore` 实装但未接入（L-04） |
| DataGenerationApp（JSONL 批处理） | ❌ 缺失 | |
| CI 生成器（GitHub Actions） | ❌ 缺失 | |
| Agent 角色分工（sage/muse/forge） | ⚠️ 简化 | alfred 有 Commander/Officer/Soldier 但 `BaseAgent::run`=`todo!()`（G-06） |
| 错误分类（20+ typed variant） | ⚠️ 简化 | alfred `ErrorKind` 有 ContextOverflow 变体但不使用（L-10） |
| JSON 修复（LLM 输出） | ❌ 缺失 | |
| git worktree 隔离 | ❌ 缺失 | alfred 子代理用 `Capabilities::clone_for_spawn`（共享 Arc），无 worktree |
| Forge Services 远程图 gRPC | ❌ 缺失 | |

### 2.3 来自 pi 的能力（自扩展 + 会话树 + IPC）

| pi 能力 | alfred 集成状态 | 证据 / 差距 |
|---|---|---|
| ExtensionAPI（最强运行时扩展） | ❌ 缺失 | alfred 扩展是静态 plugin.toml + cc 导入，无运行时 registerTool/Command/Provider |
| 运行时热加载（jiti/virtualModules） | ⚠️ 死代码 | `PluginLoader` 有 `notify` 热重载但 CLI 不调用（L-03） |
| 会话分支树（append-only DAG） | ❌ 缺失 | alfred 会话线性 |
| ~30 扩展 hook 事件 | ❌ 缺失 | alfred 内部 trait Hook，无外部事件总线 |
| Radius 云 + 多实例 supervisor | ❌ 缺失 | |
| Overflow 检测 + 自愈（25+ provider 模式） | ❌ 实现错误 | alfred 把 `NetworkFailure` 误判为 "context overflow"（L-10） |
| 重试分类（可重试 vs 不可重试） | ⚠️ 简化 | alfred 按 RateLimit/ServerError/NetworkFailure 重试，无 quota/billing 不可重试分类 |
| SQLite 物化视图（session-materialized） | ❌ 缺失 | |
| OAuth 5 provider | ❌ 缺失 | alfred 仅 ApiKey/BearerToken |
| HTML 导出 + Gist 分享 | ❌ 缺失 | |
| File mutation queue（按路径序列化） | ❌ 缺失 | alfred 并发安全工具并行，无按路径序列化 |
| 3 层沙箱（OS+QEMU+ops） | ❌ 缺失 | alfred pattern-only（L-08） |

### 2.4 来自 claude-code 的能力（生态 + 自动化 + 安全）

| claude-code 能力 | alfred 集成状态 | 证据 / 差距 |
|---|---|---|
| Plugin Marketplace | ❌ 缺失 | |
| 27+ 外部 Hooks（command/prompt/http/agent） | ❌ 缺失 | alfred 无外部 Hooks 配置 |
| auto-dream 跨会话记忆整合 | ❌ 缺失 | alfred `distill` 是关键词启发式（非 forked subagent LLM 整合） |
| Cron + RemoteTrigger（PROACTIVE/KAIROS） | ❌ 缺失 | |
| AI 分类器自动审批（yolo/bashClassifier） | ❌ 缺失 | alfred 权限 risk 全硬编码 Medium（L-06） |
| 1M 上下文 | ❌ 缺失 | |
| IDE bridge（VS Code/JetBrains/Chrome） | ❌ 缺失 | |
| ToolSearch 延迟工具加载 | ❌ 缺失 | |
| Prompt-cache 破坏检测 + 取证 | ❌ 缺失 | |
| Token budget + 收益递减检测 | ❌ 缺失 | |
| 8 层上下文压缩 | ⚠️ 简化 | alfred 5 级压缩，无 microcompact/sessionMemory/reactive/contextCollapse/historySnip |
| AutoDream/MagicDocs | ❌ 缺失 | |
| Unicode 隐藏字符攻击防护 | ❌ 缺失 | |
| 客户端密钥扫描器 | ❌ 缺失 | |
| autocompact 熔断器（连续 3 次失败停止） | ❌ 缺失 | |
| 结构化输出工具 | ❌ 缺失 | |
| 输出样式 | ❌ 缺失 | |
| Vim/语音 | ❌ 缺失 | |

### 2.5 alfred 独有 / 领先的能力（未被参考项目覆盖或做得更好）

| alfred 能力 | 领先点 |
|---|---|
| **多租户隔离**（tenant_id 贯通 server） | metacodes/cc/pi 均无真正多租户；alfred `SessionManager` per-(tenant,session) |
| **验证引擎（确定性否决 + LLM judge + CustomCheck 扩展）** | 设计最完整；cc 有 VERIFICATION_AGENT 但非确定性否决模型；metacodes/forge/pi 无 |
| **事件溯源（EventSink + SqliteEventLog）** | server 已装配；metacodes 有 EventJournal bounded；cc/pi 无 |
| **MemoryLevel::ProjectGroup 跨项目共享层级** | 结构存在（SqliteMemoryEngine 支持），但未接入生产 |
| **7 ContinuePoint 显式状态机** | 最显式的循环控制；其余项目为 while 循环或 generator |
| **5 级压缩 escalation（L2-L5 + reset）** | v7 新增，独有的分级压缩策略 |
| **task_commit_dag（依赖图任务，auto-unlock dependents）** | metacodes 有 KG DAG 但 alfred 的 task frontier 自动解锁依赖更直接 |

---

## 3. alfred 问题清单（v7 重新核验，含 v6 延续）

### 3.1 实现错误类（逻辑错误，非缺失）— 最高优先级

| 编号 | 问题 | v7 状态 | 证据（file:line） | 对比参考 |
|---|---|---|---|---|
| **E-01**（=v6 L-05） | 权限 scope 全硬编码 `Exec`，target=工具名 | ❌ 未修复 | `agent_loop.rs:850` `scope: PermissionScope::Exec`；`:875` 重复 | forgecode 按 Read/Write/Execute/Fetch 精确分类；metacodes ToolCategory |
| **E-02**（=v6 L-06） | RiskLevel 全硬编码 `Medium` | ❌ 未修复 | `agent_loop.rs:878` `risk_level: RiskLevel::Medium` | cc bashClassifier 动态；pi 分级 |
| **E-03**（=v6 L-07） | Plan 模式空壳——PlanGate 设模式但 agent_loop 不读取 | ❌ 未修复 | `agent_loop.rs` 无 `SessionMode`/`plan_mode` 引用（grep 零匹配）；`meta.rs:63-66` PlanGate 设模式 | metacodes tool_pool_filter + plan addendum；pi 禁用写工具 |
| **E-04**（=v6 L-10） | 上下文溢出错误分类——`NetworkFailure` 误判为 "context overflow" | ❌ 未修复 | `agent_loop.rs:195-199` `is_network` → "context overflow, forcing compact"；`ContextOverflow` 变体存在（`proto/error.rs:25`）但从未引用 | pi 25+ provider overflow 模式分类 |
| **E-05**（=v6 L-11） | `NullUsageSink` 硬编码——成本预算 fuse 永不触发 | ❌ 未修复 | `agent_loop.rs:574` `Arc::new(NullUsageSink)`；`error.rs:14-19` report 丢弃 | cc cost-tracker per-model；metacodes UsageTotals |
| **E-06**（=v6 L-09） | `lsp_status()` 返回 `Ready` 但无真实 LSP——误导性 | ❌ 未修复（恶化） | `perception/engine.rs:370-373` 返回 `Ready`，注释承认 tree-sitter only | metacodes 真实 LSP delta diagnostics |

**说明**：E-01/E-03/E-05 是 v6 标注的"最严重 3 项偷懒"，本次核验**全部未修复**。E-06 在 v6 是 `Unavailable`（诚实），v7 改为 `Ready`（误导），是**回退**。

### 3.2 实装但未接入（死代码）— alfred 最突出的反模式

| 编号 | 实装 | 未接入位置 | 证据 |
|---|---|---|---|
| **D-01**（=v6 L-01 部分） | `StdioMcpRegistry`（真实 JSON-RPC stdio 客户端） | CLI/server 用 `EmptyMcpRegistry` | `headless.rs:407`、`engine.rs:317` `Arc::new(EmptyMcpRegistry)` |
| **D-02**（=v6 L-02） | `DefaultConfigEngine`（6 层加载 + 热重载 + 迁移） | CLI/server 用 inline `EmptyConfig`/`StaticConfig` | grep `DefaultConfigEngine` 在 CLI/server 零匹配 |
| **D-03**（=v6 L-03） | `PluginLoader`（notify 热重载）+ `import_claude_code` | CLI `Extensions`/`ImportCc` = `println!` stub | `main.rs:51-70` |
| **D-04**（=v6 L-04） | `SqliteSessionStore`（跨重启持久化） | CLI `Continue`/`Sessions`=`todo!()`；用 `InMemorySess`/`DashMap` | `main.rs:46,49` |
| **D-05**（=v6 G-24） | `SqliteMemoryEngine`（含 distill + ProjectGroup） | CLI/server 用 `InMemoryMemoryEngine` | `headless.rs:404`、`engine.rs:314` |
| **D-06**（本次新发现） | `WebSearchTool`/`WebFetchTool`（v7 实装，reqwest 真实 HTTP） | CLI/server 生产注册列表**不含**这两个工具 | `headless.rs:79-91`、`engine.rs:123-135` 仅注册 9 工具 |
| **D-07**（本次新发现） | `SkillTool`（读 SKILL.md + YAML frontmatter） | CLI/server 生产注册列表**不含** | 同上 |
| **D-08** | MCP HTTP/WebSocket transport | 返回 "not yet implemented" | `mcp_stdio.rs:178-183` |

**反模式诊断**：alfred 有**至少 8 类真实实现从未接入生产入口**。这是"博采众长"目标的**最大障碍**——能力在仓库里存在，但用户/生产环境完全无法使用。对比四参考项目：metacodes/cc/forgecode/pi 的实装几乎全部接入各自入口（pi 例外是设计性放弃 MCP/权限）。

### 3.3 诚实 `todo!()` 阻塞核心功能

| 编号 | 位置 | 阻塞功能 | v7 状态 |
|---|---|---|---|
| **T-01**（=v6 G-06） | `swarm/agent.rs:182` `BaseAgent::run` | Swarm 编排完全不可用 | ❌ 未变 |
| **T-02**（=v6 G-23） | `swarm/commander.rs:302` `decompose_goal` | 目标分解不可用 | ❌ 未变 |
| **T-03**（=v6 G-12） | `model.rs:200` `LlmPrejudge` | 复杂度预判不可用 | ❌ 未变 |

### 3.4 薄弱环节（实装但深度远不及参考项目）

| 领域 | alfred 现状 | 最佳参考 | 差距 |
|---|---|---|---|
| **Provider 生态** | 1 个（Anthropic），`refresh_from_provider` 框架闲置 | forgecode 40+、pi 37 | 无 OpenAI/Gemini/Bedrock/Vertex/Cerebras/xAI 等 |
| **沙箱** | glob+regex pattern 匹配，20 危险模式 | metacodes Seatbelt、pi 3 层（OS+QEMU+ops）、cc SandboxManager | 无 OS 级隔离 |
| **代码智能** | tree-sitter-rust only，无 LSP | metacodes tree-sitter+LSP+TinyKG | 单语言、无 diagnostics/定义跳转 |
| **KG 查询** | HashMap token 评分 | metacodes TinyQL Cypher 编译器（8 阶段）+ BM25 | 无查询语言、无词法检索 |
| **压缩** | 5 级 escalation（SimpleCompactor） | cc 8 层（micro/session/reactive/collapse/snip） | 无 tool-call 原子性保护、无 cache-editing |
| **Hooks** | 内部 trait（before/after_tool_call/on_stop/on_event） | cc 27+ 外部事件 4 类型、pi 30+ 扩展事件 | 无外部配置、无 command/prompt/http/agent hook |
| **权限模式** | plan 枚举（不读取） | metacodes 6 模式、cc 5+auto | 无 default/accept-edits/auto/dont_ask/bypass |
| **子代理隔离** | `clone_for_spawn`（共享 Arc） | metacodes worktree、cc worktree(symlink/sparse) | 无工作空间隔离 |
| **会话模型** | 线性 + 压缩投影 | pi 分支树（append-only DAG） | 无分支探索 |
| **定时自动化** | 无 | cc PROACTIVE+KAIROS+Cron+RemoteTrigger | 完全缺失 |
| **IDE 集成** | 无 | cc bridge（VS Code/JetBrains/Chrome） | 完全缺失 |
| **插件分发** | plugin.toml + cc 导入（未接入） | cc Marketplace | 无市场 |
| **安全防护** | 无 | cc Unicode 攻击防护 + 密钥扫描器 | 完全缺失 |
| **JSON 修复** | 无 | forgecode forge_json_repair | LLM 输出畸形 JSON 无修复 |

### 3.5 v6 → v7 实际改善（仅 2 项修复 + 3 项增强）

| 项目 | v6 状态 | v7 状态 | 证据 |
|---|---|---|---|
| L-12 WebSearch/WebFetch | `Err("not implemented")` | ✅ 修复（reqwest 真实 HTTP） | `meta.rs:360-407`、`458-518` |
| ZeroGainTracker | 无 | ✅ 新增 | `agent_loop.rs:84,1046,1097` |
| 5 级压缩 escalation | boundary-move | ✅ 新增（L2-L5 + reset） | `memory/compactor.rs` + 测试 |
| `refresh_from_provider` | 无 | ✅ 新增框架（生产仍只注册 1 模型） | `model.rs:63` |
| 测试套件 | ~388 | ~414（+compactor escalation/memory hierarchical/perception diagnostics/tool behavior/verification deep_verify） | grep 计数 |

**净评估**：v6 的 16 项核验问题中，**仅 1 项实质性修复**（L-12），其余 15 项保持。新增能力（ZeroGain/5 级压缩）是真实增强，但未触及生产装配断裂（D 系列）与实现错误（E 系列）。

---

## 4. 集成度评分卡

按"博采众长"目标，对 alfred 各能力域评分（0-10，10=达到或超越最佳参考）：

| 能力域 | 评分 | 依据 |
|---|---|---|
| AgentLoop 主循环 | **7** | 7 ContinuePoint + 4 fuse + 并行/串行调度，结构优秀；扣分：E-04 overflow 误判、E-05 usage 不追踪、无 cache_break/prefetch |
| 工具系统 | **5** | 15 工具定义齐全；扣分：生产只注册 9（D-06/D-07 死代码）、无 ToolSearch、无 CodeMap/FindSymbol |
| 记忆系统 | **5** | 3 通道+KG+ProjectGroup 结构齐全；扣分：Sqlite 死代码（D-05）、KG 无 Cypher/BM25、distill 关键词级 |
| 上下文压缩 | **6** | 5 级 escalation 创新；扣分：无 tool-call 原子性、无 micro/reactive/collapse |
| 代码智能 | **3** | tree-sitter-rust only；扣分：无真实 LSP（E-06 误导）、单语言、无 CodeMap 工具 |
| 权限系统 | **2** | 引擎实装但 E-01 scope 硬编码、E-02 risk 硬编码、仅 plan 枚举不读取（E-03） |
| 沙箱 | **2** | pattern-only（L-08），无 OS 隔离 |
| 验证系统 | **8** | 确定性否决+LLM judge+CustomCheck，设计最完整且已装配 |
| 子代理/Swarm | **2** | 结构齐全但 T-01/T-02 todo!()，无 worktree 隔离 |
| MCP | **1** | Empty 装配，Stdio 死代码（D-01），HTTP/WS 未实装（D-08） |
| Provider 支持 | **1** | 仅 Anthropic，框架闲置 |
| 配置系统 | **2** | DefaultConfigEngine 死代码（D-02），CLI/server 用 inline stub |
| 插件系统 | **2** | PluginLoader 死代码（D-03），无运行时扩展 API |
| 会话持久化 | **2** | SqliteSessionStore 死代码（D-04），Continue/Sessions=todo!() |
| 多租户 | **8** | tenant_id 贯通，五项目唯一真正多租户 |
| 事件溯源 | **7** | EventSink+SqliteEventLog 已装配 |
| Hooks/自动化 | **1** | 内部 trait，无外部配置，无定时自动化 |
| 安全防护 | **2** | 无 Unicode 防护、无密钥扫描、无 OS 沙箱 |
| IDE/分发 | **0** | 无 IDE bridge、无 Marketplace |

**加权总分：约 3.5/10（若只算"已装配且正确"的能力）；架构覆盖分：约 7.5/10（若算"实装存在"）。差距主要来自"装配断裂"与"实现错误"。**

---

## 5. 修复优先级建议（基于"博采众长"目标）

### P0 — 实现错误修复（不修复则现有功能误导/失效）

1. **E-01 权限 scope**：`Tool::check_permission` 已返回 `PermissionDecision`，应在 `dispatch_tools` 用 `tool.def().permission_scope_hint()` 或按工具类型映射 scope（Read 工具→`Read`、Bash→`Exec`、WebFetch→`Net`、Skill→`Mcp`），target 用实际路径/命令而非工具名。
2. **E-03 Plan 模式**：`build_and_stream` 应读 `session.mode()`，Plan 模式下过滤工具集（仅 Read/Glob/Grep/Task）+ 注入 plan-mode 系统提示段（参考 metacodes `tool_pool_filter` + `PLAN_MODE_INSTRUCTIONS`）。
3. **E-05 Usage 追踪**：实现真实 `UsageSink`（累积 input/output/cache token + 按 model 价格算 USD），注入 `CostBudgetGuard`。
4. **E-04 Overflow 分类**：agent_loop 应 match `ErrorKind::ContextOverflow`（已存在变体）→ compact 重试；`NetworkFailure` → 网络重试（不 compact）。
5. **E-06 LSP 状态**：回退为 `Unavailable` 或实装真实 LSP（勿误导）。
6. **E-02 RiskLevel**：按工具 `is_destructive`/`is_read_only` + 输入特征（路径深度/命令危险度）动态评级。

### P0 — 死代码接入（不接入则"博采众长"名不副实）

7. **D-05 SqliteMemoryEngine**：替换 `InMemoryMemoryEngine` → 跨重启记忆 + KG 持久化 + ProjectGroup 生效。
8. **D-04 SqliteSessionStore**：接入 + 实现 `Continue`/`Sessions` 命令 → 跨重启会话恢复。
9. **D-06/D-07 WebSearch/WebFetch/Skill**：加入 headless.rs/engine.rs 生产注册列表。
10. **D-01 StdioMcpRegistry**：替换 `EmptyMcpRegistry` → MCP stdio 可用。
11. **D-02 DefaultConfigEngine**：替换 inline `EmptyConfig`/`StaticConfig` → 6 层配置生效。
12. **D-03 PluginLoader/import_cc**：CLI `Extensions`/`ImportCc` 调用真实加载器。

### P1 — 核心 `todo!()` 实装

13. **T-01/T-02 Swarm**：`BaseAgent::run` 用 `caps.provider` + `AgentLoop::run`；`decompose_goal` 用 LLM 分解（参考 metacodes KG DAG self-claim）。
14. **T-03 LlmPrejudge**：async `assess_complexity` 重构。

### P1 — 补齐参考项目硬能力

15. **Provider 生态**：至少加 OpenAI + Gemini（metacodes 3 provider 的 Provider vtable 模式可直接借鉴）。
16. **真实 LSP**：或诚实标注 Unavailable + 接入 LSP client（参考 metacodes `lsp/service.zig`）。
17. **外部 Hooks**：实现 command 类型 hook + 至少 PreToolUse/PostToolUse/Stop 事件（参考 metacodes 5 事件最小集）。
18. **OS 沙箱**：至少 macOS Seatbelt（参考 metacodes `sandbox/exec.zig`）。
19. **Doom-loop 后缀检测**：在 ZeroGainTracker 基础上加后缀序列模式（参考 forgecode `doom_loop.rs`）。
20. **cache_break 检测**（参考 metacodes/cc）。
21. **会话分支树**（参考 pi append-only DAG）。

### P2 — 前沿能力

22. 定时自动化（cc Cron/PROACTIVE）
23. Plugin Marketplace（cc）
24. IDE bridge（cc）
25. auto-dream 记忆整合（cc）
26. Unicode/密钥安全防护（cc）
27. ToolSearch 延迟加载（cc）
28. TinyQL Cypher KG 查询（metacodes）
29. C ABI 嵌入式 SDK（metacodes）

---

## 6. 与 v6 报告的衔接说明

本报告（v7）整合并取代以下内容：
- **`AGENT_PRODUCT_COMPARISON.md`**（四项目设计对比，13 大类 80+ 子项）：保留为附件参考资料，本报告 §1-2 为其 alfred 视角的再加工。
- **`AGENT_KERNEL_COMPARISON.md`** §0-9（v5 内核对比）：本报告 §2-4 为其延续与 alfred 重新核验。
- **`AGENT_KERNEL_COMPARISON.md`** §10（v5 跨项目深度能力嗅探，30+ 项）：本报告 §2.1-2.4 已将每项映射到 alfred 集成状态。
- **`AGENT_KERNEL_COMPARISON.md`** §11（v6 谎言检测，L-01~L-12）：本报告 §3.1（E-01~E-06）+ §3.2（D-01~D-08）为其 v7 重新核验延续。编号映射：E-01=L-05, E-02=L-06, E-03=L-07, E-04=L-10, E-05=L-11, E-06=L-09；D-01=L-01, D-02=L-02, D-03=L-03, D-04=L-04, D-05=G-24；T-01=G-06, T-02=G-23, T-03=G-12。**v6 的 G-01/02/03/15/04/16/17/18/19/20/21/22（已修复项）本报告不再列。**

**v7 新增发现**（v6 未覆盖）：
- D-06：WebSearch/WebFetch 实装但未注册到生产（v6 时是"未实装"，v7 变为"实装但死代码"——状态变化但问题依旧）。
- D-07：SkillTool 未注册到生产。
- E-06 回退：`lsp_status` 从诚实的 `Unavailable` 改为误导的 `Ready`。
- 5 级压缩 escalation 与 ZeroGainTracker 为 v7 真实增强（计入评分）。

---

## 附录 A：五项目核心能力速查矩阵（alfred 集成度标注）

| 能力 | alfred | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|---|
| AgentLoop 状态机 | ✅ 7 ContinuePoint | ✅ while+StopReason | ✅ Orchestrator | ✅ 两层 loop | ✅ generator |
| 并行工具调度 | ✅ | ✅ thread_pool(8) | ✅ join_all | ✅ parallel | ✅ Promise.all |
| 4 熔断器 | ✅（ZeroGain+SameToolError+Cost+MaxIter） | ✅（ZeroGain+same-tool-error） | ⚠️ doom-loop | ❌ | ⚠️ taskBudget |
| Todo/Task | ✅ task_commit_dag | ✅ KG 投影 | ✅ todo_write | ❌（扩展） | ✅ Task v2 |
| Plan 模式 | ❌ E-03 空壳 | ✅ tool_filter+addendum | ✅ plan+muse | ❌（扩展） | ✅ ExitPlanModeV2 |
| Worktree 隔离 | ❌ | ✅ | ✅ --sandbox | ❌（扩展） | ✅ |
| 子代理 | ✅ AgentTool（装配） | ✅ Task/TaskBatch | ✅ Task+3 agent | ❌（扩展） | ✅ Agent+fork |
| Swarm | ⚠️ T-01/T-02 todo!() | ✅ teammate+mailbox | ❌ | ❌ | ✅ Team+Coordinator |
| 验证引擎 | ✅ 确定性否决+LLM judge | ❌ | ⚠️ 约定式 | ❌ | ✅ VERIFICATION_AGENT |
| KG 记忆 | ⚠️ 简化（无 Cypher） | ✅ TinyKG+Cypher+BM25 | ✅ 远程图 | ❌ | ❌ |
| 跨会话记忆 | ⚠️ distill 关键词级 | ✅ TinyKG 持久 | ✅ 远程索引 | ❌ | ✅ auto-dream |
| 上下文压缩 | ✅ 5 级 escalation | ✅ summarize+micro | ✅ 策略组合 | ✅ turn-aware | ✅ 8 层 |
| cache_break 检测 | ❌ | ✅ | ❌ | ❌ | ✅ 取证 |
| stream_prefetch | ❌ | ✅ | ❌ | ❌ | ⚠️ boot prefetch |
| Tree-sitter | ✅ rust only | ✅ | ❌ | ❌ | ❌ |
| LSP | ❌ E-06 误导 | ✅ delta diagnostics | ❌ | ❌ | ✅ feature-gated |
| CodeMap/FindSymbol | ❌ | ✅ | ❌ | ❌ | ❌ |
| 权限引擎 | ⚠️ E-01/E-02 硬编码 | ✅ 6 模式+决策链 | ✅ Policy 树（restricted） | ❌ 无 | ✅ 5 模式+分类器 |
| OS 沙箱 | ❌ pattern-only | ✅ Seatbelt | ⚠️ worktree | ✅ 扩展 3 层 | ✅ SandboxManager |
| MCP | ❌ D-01 Empty | ✅ stdio+elicitation | ✅ stdio+HTTP+OAuth | ❌ 不做 | ✅ 全协议栈 |
| Provider 数 | 1 | 3 | 40+ | 37 | 1 系（3 部署） |
| 多租户 | ✅ tenant_id 贯通 | ⚠️ per-session | ⚠️ workspace | ❌ | ❌ |
| 事件溯源 | ✅ SqliteEventLog | ✅ EventJournal | ❌ | ❌ | ✅ OTel |
| 会话持久化 | ❌ D-04 死代码 | ✅ JSONL+meta | ✅ SQLite Diesel | ✅ JSONL/SQLite 树 | ✅ transcripts |
| 会话分支 | ❌ | ❌ | ⚠️ 父子树 | ✅ DAG 树 | ⚠️ fork |
| 外部 Hooks | ❌ | ✅ 5 事件 | ✅ 6 生命周期 | ✅ 30+ 扩展 | ✅ 27+ 4 类型 |
| 定时自动化 | ❌ | ❌ | ❌（CI 产物） | ❌ | ✅ Cron+PROACTIVE+KAIROS |
| IDE 集成 | ❌ | ❌（C ABI 替代） | ✅ VS Code 扩展 | ⚠️ IPC supervisor | ✅ bridge |
| Plugin 分发 | ❌ D-03 死代码 | ⚠️ 插件目录 | ⚠️ skills/commands | ✅ package.json | ✅ Marketplace |
| Skills | ✅（未注册生产 D-07） | ✅ 5 级+硬过滤 | ✅ | ✅ agentskills.io | ✅ paths glob 激活 |
| 配置引擎 | ❌ D-02 死代码 | ✅ 5 层 | ✅ 多源 | ✅ 项目信任 | ✅ 6 源 |
| Unicode 安全 | ❌ | ❌ | ❌ | ❌ | ✅ |
| 密钥扫描 | ❌ | ❌ | ❌ | ❌ | ✅ |
| 录制/回放 | ❌ | ✅ recorder | ❌ | ❌ | ❌ |
| C ABI SDK | ❌ | ✅ abi_v1 | ❌ | ❌ | ❌ |

## 附录 B：审查方法与数据完整性声明

- **alfred 核验**：explorer agent 逐文件读取 `agent_loop.rs`/`meta.rs`/`headless.rs`/`engine.rs`/`main.rs`/`lib.rs`(sandbox)/`engine.rs`(perception)/`error.rs`/`agent.rs`(swarm)/`commander.rs`/`model.rs`/`compactor.rs`/`mcp_stdio.rs`/`loader.rs`/`import_cc.rs`，附 file:line + 代码引用。所有"未修复"结论均有 grep 零匹配或代码原文佐证。
- **参考项目数据**：来自 `AGENT_PRODUCT_COMPARISON.md`（同目录）的 explorer agent 深度遍历结果（metacodes/forgecode/pi/claude-code 各一份完整架构分析）。
- **测试计数**：grep `#[test]`|`#[tokio::test]` 得 crates ~290 + tests/ ~115 + benches/ ~9 ≈ 414（commit message 声称 368+，以 grep 为准）。
- **未运行 `cargo test`**：本次为只读审查；如需运行验证可另起任务。
- **局限性**：参考项目为 2026-07-29 快照，alfred 为 2026-07-30 HEAD；若参考项目后续演进，部分对比点可能变化。

---

*报告结束。v7 整合版：在 v6 谎言检测基础上重新核验 alfred HEAD，确认 16 项中仅 1 项实质修复，新增 D-06/D-07/E-06 三项发现，给出"博采众长"目标达成度约 55% 的评估与分级修复路线。*
