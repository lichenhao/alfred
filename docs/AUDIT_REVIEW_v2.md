# alfred 全面审计 Review v2 — 偏离点确认 + 修复方案 + 执行计划

> 审计日期：2026-07-27（v2，基于更新后的 issues P-01~P-15）
> 审计范围：`issues/` 全部 15 个 issue + `docs/` 设计文档 + 全部 15 crate 源码 + `presets/` 目录
> 审计方法：逐条核对 issues 与当前代码、交叉验证 ARCHITECTURE.md / TECHNICAL_DESIGN.md / reference-extract 三参考项目、确认修复方案可行性与依赖约束

---

## 1. Issues 确认结果

### 1.1 全量状态总览

| Issue | 优先级 | 描述准确性 | 当前代码状态 | 需修复 |
|---|---|---|---|---|
| P-01 | P0 | ✅ | 正则+按行split，无 tree-sitter/lsp-types 依赖 | ✅ |
| P-02 | P1 | ✅ 已更新 | in-memory HashMap，无持久化；方案已改为借鉴 metacodes | ✅ |
| P-03 | P2 | ⚠️ 部分已修 | Goal API 已接入 GoalCommander；多租户3处硬编码 `"default"`；session_events 空流 | ✅ 部分 |
| P-04 | P1 | ✅ | regex_lite + 子串匹配，无 tree-sitter | ✅ |
| P-05 | P2 | ✅ | refresh_from_provider + LlmPrejudge 仍空 | ✅ |
| P-06 | P2 | ✅ | H2/H3 降级 H1，protocol 硬编码 | ✅ |
| P-07 | P1 | ⚠️ 部分已修 | run() 已执行 caps.shell；权限桥接仍 `contains()` 子串匹配 | ✅ 部分 |
| P-08 | P3 | ✅ | Task list 仍 placeholder | ✅ |
| P-09 | P2 | ✅ | LLM Judge 占位；NoSyntaxError 子串扫描 | ✅ |
| P-10 | P3 | ✅ | watcher 仍 `mem::forget` 泄漏 | ✅ |
| P-11 | P0 | ✅ | GAP_ANALYSIS 仍 52✅/0⚠️/0❌，自相矛盾 | ✅ |
| P-12 | P3 | ✅ | MVP/Wave 注释遍布 14 处（见 §3.1） | ✅ |
| P-13 | P1 | ✅ 已更新 | perception 存储未实现（依赖 P-01+P-14） | ✅ |
| P-14 | P0 | ✅ 已更新 | 事件溯源基础设施未实现；P-02 已解耦不依赖 P-14 | ✅ |
| P-15 | P0 | ✅ 新增 | ARCHITECTURE.md 需多处对齐修正 | ✅ |

### 1.2 P-14 关键修正确认

P-14 修订后的关键变化：
- **P-02 已解耦**：memory 数据恢复由 SQLite 状态表保证（借鉴 metacodes），P-14 事件 log 仅做可观测/重放，不承担数据恢复
- **P-13 仍依赖 P-14**：perception 存储分层需要事件 log 记录 `triggered_by`
- **依赖链简化**：P-02 可独立推进，不再被 P-14 阻塞

### 1.3 P-02 关键修正确认

P-02 修订后明确：
- 借鉴 metacodes 的 bincode + suspend.json 分层落盘（SessionStore 已有 SqliteSessionStore 用 bincode）
- KG/auto_mem 用 SQLite 状态表（非事件溯源）
- 首版用 SQLite FTS5，hnswlib 后续
- **不依赖 P-14**，可独立推进

---

## 2. Issues 之外发现的新偏离点

### 2.1 🔴 系统提示词完全为空——presets 未接入

**问题**：
- `presets/prompts/` 有 5 个 section 文件（intro/role/actions/env/output_efficiency），对应 cc/metacodes 的 6 section 结构
- `PromptRegistry` 有 `register()` 方法但**全代码库无任何调用**
- `build_system_prompt()` 调用 `self.prompts.render()`，但 registry 中 sections 为空 → system prompt 恒为空字符串
- ARCHITECTURE.md §8.5 明确要求 9 个 section 的动态注入顺序，但代码只注入了 memory_context 一个 override

**与参考项目对比**：
- cc：`systemPrompt.ts` 有 6 静态 section（INTRO→ROLE→DOING_TASKS→ACTIONS→TONE→OUTPUT_EFFICIENCY）+ 动态 section
- metacodes：`system_prompt.zig:200-250` 有 comptime 常量 section，结构完全一致
- alfred presets 文件内容已对齐 cc/metacodes，但**没有被代码加载**

**影响**：agent 无身份、无行为准则、无工具使用指导——等于"无系统提示词的裸 LLM"。

**修复方案**：
1. 新增 `alfred-core/src/prompt/sections.rs`：定义 6 个静态 section（StaticPromptSection）+ 动态 section
2. section 文本从 `presets/prompts/` 加载（编译期 `include_str!` 或运行时加载）
3. `AlfredBuilder::build()` 自动注册默认 section 到 PromptRegistry
4. section 内容直接从 cc/metacodes 参考文本适配（不自行设计），alfred 化仅为改名字

### 2.2 🔴 presets 目录位置错误

**问题**：`presets/` 当前在 `docs/presets/`，但 presets 是项目运行时核心内容（系统提示词、默认配置、模型目录），不是文档。

**修复**：移动到项目根目录 `presets/`，与 `docs/` 同级。

### 2.3 🟠 EventEnvelope 已定义但未在 SSE 层使用

**问题**：上一轮添加了 `EventEnvelope`（id/turn_index/trace_id/timestamp/type/payload），但 `emit()` 仍只发送 `envelope.payload`。SSE 消费者收不到 envelope 元数据。

**修复**：`AgentStream` Item 类型改为 `EventEnvelope`，或在 SSE 层（router.rs）附加元数据。这与 P-14 事件溯源有交集——envelope 元数据应直接来自 EventLog。

### 2.4 🟠 goal_events SSE 流设计缺陷

**问题**：`create_goal` 用 `mpsc::Sender` 推送事件，但 `goal_events` 端点创建独立 channel 不订阅。goal task 事件无法到达 SSE 客户端。

**修复**：改用 `broadcast::Sender<AgentEvent>`，goal task 和 SSE 端点各持 receiver。

### 2.5 🟡 alfred-trace 放置位置未确定

**问题**：P-14 要求统一 `alfred-trace` 基础设施，但：
- `alfred-core` 禁止依赖 `rusqlite`（§4.2 依赖铁律）
- `alfred-core` 的 `agent_loop` 需要产出事件（ContinuePoint/fuse/tool dispatch）
- EventLog trait 需定义在 core，SQLite 实现需在 infra

**修复方案**：
- `alfred-core/src/trace.rs`：定义 `EventSink` trait（类似 `UsageSink` 模式），`NoopEventSink`
- `alfred-infra/src/trace.rs`：`SqliteEventLog` 实现 `EventSink`，WAL 模式
- `Capabilities` 新增 `event_sink: Arc<dyn EventSink>` 字段
- 不新建 `alfred-trace` crate（避免 15→16 crate 拓扑变动）

### 2.6 🟡 BaseAgent.run 的 echo 命令跨平台问题

**问题**：上一轮修复让 BaseAgent.run 执行 `echo` 命令，但 Windows PowerShell 中 `echo` 行为不同，且 `CommandSpec` 无 env/cwd 字段。

**修复**：BaseAgent 应改为通过 `caps` 调用真实 AgentLoop（需 provider/tools/router 通过 caps 传入），或至少使用跨平台安全的命令。P-07 issue 明确要求"真正调用 AgentLoop 或至少执行 tools 完成最小任务"。

---

## 3. 代码残留问题全量扫描

### 3.1 MVP/Wave/简化/占位 残留（14 处）

| 文件:行 | 残留内容 | 对应 Issue |
|---|---|---|
| `alfred-core/src/memory.rs:75` | `Noop 实现（MVP / 精简部署用）` | P-12 |
| `alfred-core/src/model.rs:65` | `TODO: Wave 3 实现` | P-05 |
| `alfred-core/src/model.rs:189` | `TODO: Wave 3 实现` | P-05 |
| `alfred-memory/src/lib.rs:1` | `in-memory MVP` | P-02/P-12 |
| `alfred-memory/src/lib.rs:3` | `Wave 2 B3...Wave 3 才加持久化` | P-02/P-12 |
| `alfred-memory/src/lib.rs:54` | `Wave 2 MVP，无持久化` | P-02/P-12 |
| `alfred-perception/src/lib.rs:3` | `Wave 2 B4` | P-01/P-12 |
| `alfred-perception/src/symbols.rs:3` | `Wave 2 范围...Wave 3 引入 tree-sitter` | P-01/P-12 |
| `alfred-perception/src/callgraph.rs:3` | `Wave 2 简化方案` | P-01/P-12 |
| `alfred-sandbox/src/lib.rs:3` | `Wave 2 B2 交付物` | P-04/P-12 |
| `alfred-sandbox/src/patterns.rs:4` | `Wave 4 D2` | P-04/P-12 |
| `alfred-verification/src/checks.rs:153` | `Wave 2 B5` | P-09/P-12 |
| `alfred-verification/src/lib.rs:3` | `Wave 2 B5` | P-09/P-12 |
| `alfred-extensions/src/loader.rs:232` | `简化：泄漏 watcher` | P-10 |

### 3.2 硬编码 "default" tenant（3 处）

| 文件:行 | 端点 | 修复 |
|---|---|---|
| `router.rs:100` | `DELETE /sessions/:id` | 从 header 提取 tenant |
| `router.rs:216` | `POST /sessions/:id/interrupt` | 从 header 提取 tenant |
| `router.rs:280` | `POST /sessions/:id/continue` | 从 header 提取 tenant |

### 3.3 空流端点（2 处）

| 文件:行 | 端点 | 修复 |
|---|---|---|
| `router.rs:166` | `GET /sessions/:id/events` | 从 SessionManager 获取 event_tx |
| `router.rs:427` | `GET /goals/:id/events` | 改用 broadcast::Sender |

---

## 4. 修复方案确认

### 4.1 P-14 事件溯源（P0）—— trait 在 core，实现在 infra

**架构决策**：
- `alfred-core/src/trace.rs`：`EventSink` trait + `NoopEventSink` + `Event`/`Span` 类型
- `alfred-infra/src/trace.rs`：`SqliteEventLog` 实现 `EventSink`（WAL 模式）
- `Capabilities` 新增 `event_sink: Arc<dyn EventSink>` 字段
- `LoopEngine` 在关键操作处调用 `caps.event_sink.append(event)`
- 不新建 `alfred-trace` crate

**事件类型**：按 P-14 §各 crate 事件清单定义，`Event` payload 用 `serde_json::Value`

**WAL 语义**：`SqliteEventLog::append()` 先写 SQLite WAL 再返回，业务逻辑在 append 成功后执行

**风险**：
- SQLite Connection 不是 `Send`——用 `Arc<Mutex<Connection>>` 或 `spawn_blocking`
- `Capabilities` 新增字段影响所有构造点（6 处 `Capabilities::minimal` + 2 处 `Capabilities { }`）

### 4.2 P-01 perception tree-sitter（P0）—— 最大单项工作量

**依赖引入**：
- workspace `Cargo.toml` 加 `tree-sitter = "0.25"` + `tree-sitter-rust`/`tree-sitter-python`/`tree-sitter-typescript` + `lsp-types = "0.95"`
- `alfred-perception/Cargo.toml` 引入上述依赖

**改造范围**：
- `ast.rs`：删除按行 split，改用 tree-sitter Parser::parse → 递归生成 AstNode 树
- `symbols.rs`：删除 8 个正则，改用 tree-sitter Query（每语言一套 symbol query）
- `callgraph.rs`：删除花括号匹配，基于 AST function body 子树查 call_expression
- `engine.rs`：LSP 首版只做 AST 降级，`lsp_status()` 返回 `Unavailable`（诚实标注，不用 feature flag 假装 Ready）

**参考项目**：
- cc：仅 Bash AST（tree-sitter-bash），不做多语言
- metacodes：LSP + tree-sitter 多语言，有 LSP Warming
- alfred 集两者：tree-sitter 多语言 AST（借鉴 metacodes）+ LSP Warming（借鉴 metacodes）

**风险**：
- tree-sitter 0.25 的 grammar crate 版本兼容性
- Windows MSVC 编译 tree-sitter C 代码需 `cc` crate（tree-sitter 的 build.rs 已处理）
- 工作量 ~3-4h

### 4.3 P-04 sandbox tree-sitter（P1）—— 与 P-01 并行

**改造范围**：
- workspace 加 `tree-sitter-bash`
- `patterns.rs` 新增 `ast_analyze`：parse 命令 → 遍历 AST → 检测 quoteContext / compoundStructure
- `dangerousPatterns` 保留作为快速预筛
- 删除 `regex_lite`（自写的非通用 regex 引擎）
- 新增绕过测试（引号/变量/base64/子shell）

**风险**：tree-sitter-bash 对 PowerShell 不支持，PowerShell 保留正则降级

### 4.4 P-02 memory 持久化（P1）—— 借鉴 metacodes，不依赖 P-14

**方案**（已更新）：
- `SqliteMemoryEngine` 实现 `MemoryEngine` trait
- 三通道 + TaskDAG 各自 SQLite 表（WAL 模式）
- `kg_scoped_recall` 首版 SQLite FTS5
- `InMemoryMemoryEngine` 保留为测试用
- `AlfredBuilder` 默认装配 `SqliteMemoryEngine`
- 配合 §19 session 恢复

**参考项目**：
- metacodes：bincode + suspend.json + sqlite KG
- pi：JSONL append-only
- alfred 采纳：metacodes 方案（bincode SessionStore 已有 + SQLite KG 新增）

**风险**：SQLite Connection Send 问题，用 `spawn_blocking` 包装

### 4.5 P-13 perception 存储（P1）—— 依赖 P-01 + P-14

**方案**：
- `PerceptionStore`：SQLite 投影表（symbols/call_edges/dep_edges）
- `PerceptionIndex`：内存 HashMap（查询热路径）
- AST LRU 缓存（不入库）
- 事件纳入 P-14 统一 EventLog（`crate = "alfred-perception"`）
- 启动：snapshot → replay events → 重建投影 → load 内存
- `kg_bridge.rs`：导出符号为 `CodeSymbol` MemoryEntity

### 4.6 P-07 swarm agent 实质化（P1）—— 需重新审视

**当前状态**：run() 执行 `echo` 命令，方式简陋且跨平台不兼容。

**修正方案**：
- 新增 `LoopAgent`：包装 `AgentLoop::run`，通过 caps 获取 provider/tools/router
- `BaseAgent` 降级为测试桩，移到 `test_support.rs`
- `handle_permission_request` 改为基于 `tool.is_read_only` 属性判定
- 删除 `contains("Read")` 子串匹配

**参考项目**：
- cc：coordinator + teammate（fork + 继承上下文）
- metacodes：swarm + teammate（协议不全）
- alfred：分层 GoalCommander→Officer→Soldier（借鉴两者）

### 4.7 P-03 server 修正（P2）—— 部分已修

**剩余修复**：
- 从 `X-Tenant-Id` header 提取 tenant，替换 3 处硬编码 `"default"`
- `session_events`：从 SessionManager 获取 event_tx receiver，转 SSE
- `goal_events`：改用 `broadcast::Sender`

### 4.8 P-15 ARCHITECTURE.md 对齐（P0）—— 文档修正

**修正清单**（按 P-15 issue）：
- §23 重写：阶段 1-15 → 依赖拓扑层 L0-L12
- §4.2 补依赖：tree-sitter/lsp-types/tree-sitter-bash/alfred-trace
- §6.8 补 SqliteMemoryEngine 规格
- §6.9 补 tree-sitter/LSP 实现约束
- §13.3 补 tree-sitter AST status 注释
- §17 新增 §17.8 事件溯源与重放
- §19.1 补跨 crate 恢复协调
- §2.5 补事件溯源对比行
- 全文删除 MVP/Wave/Phase N 残留

### 4.9 系统提示词接入（新发现 #2.1）—— 借鉴 cc/metacodes

**方案**：
- `presets/` 移到项目根目录
- `alfred-core/src/prompt/sections.rs`：6 静态 section + 动态 section
- section 文本从 `presets/prompts/*.md` 加载（`include_str!` 编译期嵌入）
- section 内容直接从 cc/metacodes 参考文本适配，不自行设计
- `AlfredBuilder::build()` 自动注册默认 section
- 动态 section（ENV/MEMORY_RECALL/TASK_FRONTIER）在 `build_system_prompt()` 中已部分实现（memory_context override），需扩展为正式 section

---

## 5. 执行计划

### 5.1 依赖拓扑

```
L0: P-11 (GAP 修正) + P-12 (注释清理) + P-15 (文档对齐) + presets 移动 + #2.1 系统提示词
     ↓                                    ↓
L1: P-14 (EventSink trait + SqliteEventLog)  ←─ #2.5 trace 放置
     ↓
L2: P-01 (perception tree-sitter) ──┐  P-04 (sandbox tree-sitter) ──┐
     ↓                               │                                │
L3: P-13 (perception 存储) ──────────┘  P-02 (memory SQLite) ────────┤
     ↓                                                                    │
L4: P-07 (swarm LoopAgent) ── P-09 (verification, 依赖 P-01) ──────────┤
     ↓                                                                    │
L5: P-03 (server 多租户/SSE) ── P-05 (model router) ── P-06 (net H2/H3)─┤
     ↓                                                                    │
L6: P-08 (task tool, 依赖 P-02) ── P-10 (watcher 修复) ────────────────┘
```

### 5.2 分层执行

**层 0 — 基线修正（无依赖，立即执行，~3h）**

| 任务 | Issue | 工时 | 说明 |
|---|---|---|---|
| GAP_ANALYSIS 三态修正 | P-11 | 0.5h | ✅/🟡/🔴 三态 |
| MVP/Wave 注释清理 | P-12 | 0.5h | 14 处 → `TODO: 见 issues/P-XX` |
| ARCHITECTURE.md 对齐 | P-15 | 1h | §23 重写 + §4.2/§6.8/§6.9/§17/§19 补充 |
| presets 移到根目录 | #2.2 | 0.1h | `docs/presets/` → `presets/` |
| 系统提示词接入 | #2.1 | 1h | 6 section 从 presets 加载 + AlfredBuilder 注册 |

**层 1 — 事件溯源基础设施（~2h）**

| 任务 | Issue | 工时 | 说明 |
|---|---|---|---|
| EventSink trait + NoopEventSink | P-14 | 0.5h | `alfred-core/src/trace.rs` |
| Capabilities 新增 event_sink 字段 | P-14 | 0.5h | 影响 8 处构造点 |
| SqliteEventLog 实现 | P-14 | 0.5h | `alfred-infra/src/trace.rs`，WAL |
| EventEnvelope SSE 层接入 | #2.3 | 0.5h | AgentStream → EventEnvelope |

**层 2 — tree-sitter 改造（~5h，可并行）**

| 任务 | Issue | 工时 | 并行 |
|---|---|---|---|
| workspace 加 tree-sitter 依赖 | P-01/P-04 | 0.5h | 前置 |
| perception AST+symbols+callgraph | P-01 | 3h | 与 P-04 并行 |
| sandbox AST 安全分析 | P-04 | 2h | 与 P-01 并行 |

**层 3 — 核心能力补完（~4h）**

| 任务 | Issue | 工时 | 依赖 |
|---|---|---|---|
| memory SqliteMemoryEngine | P-02 | 2h | 独立（不依赖 P-14） |
| perception 存储分层 | P-13 | 2h | P-01 + P-14 |

**层 4 — agent 实质化 + 验证（~3h）**

| 任务 | Issue | 工时 | 依赖 |
|---|---|---|---|
| swarm LoopAgent + 权限桥接 | P-07 | 1.5h | 独立 |
| verification LLM Judge + NoSyntaxError | P-09 | 1.5h | P-01 |

**层 5 — 服务化 + 设计能力（~4h）**

| 任务 | Issue | 工时 | 依赖 |
|---|---|---|---|
| server 多租户 + SSE + goal_events | P-03 | 1.5h | P-07 |
| model router refresh + LlmPrejudge | P-05 | 1h | 独立 |
| net H2/H3 | P-06 | 1.5h | 独立 |

**层 6 — 收尾（~1h）**

| 任务 | Issue | 工时 | 依赖 |
|---|---|---|---|
| Task 工具接入 TaskDAG | P-08 | 0.5h | P-02 |
| extension watcher 修复 | P-10 | 0.5h | 独立 |

**总工时估算：~22h**（层 2/3 可多 agent 并行，实际墙钟时间 ~15h）

### 5.3 并行执行策略

按用户要求"分阶段通过多 agent 并行加速"：

| 并行组 | Agent 数 | 任务 | 前置 |
|---|---|---|---|
| 组 A | 3 | P-11 + P-12 + P-15 | 无 |
| 组 B | 1 | presets 移动 + 系统提示词接入 | 无 |
| 组 C | 1 | P-14 EventSink 基础设施 | 组 A 完成 |
| 组 D | 2 | P-01 perception + P-04 sandbox | 组 C 完成（P-01 需 EventSink） |
| 组 E | 2 | P-02 memory + P-07 swarm | 组 C 完成 |
| 组 F | 2 | P-13 perception 存储 + P-09 verification | 组 D 完成 |
| 组 G | 3 | P-03 server + P-05 model + P-06 net | 组 E/F 完成 |
| 组 H | 2 | P-08 task + P-10 watcher | 组 G 完成 |

---

## 6. 风险评估

| 风险 | 影响 | 缓解 | 概率 |
|---|---|---|---|
| tree-sitter C 代码 Windows MSVC 编译 | P-01/P-04 阻塞 | `bundled` feature + `cc` crate，提前验证 | 中 |
| tree-sitter grammar 版本不兼容 | AST parse 失败 | 锁定 0.25 + 兼容 grammar | 低 |
| SQLite Connection Send 问题 | P-02/P-14 编译失败 | `spawn_blocking` 或 `Arc<Mutex<Connection>>` | 中 |
| Capabilities 新增字段回归 | 全 workspace 编译失败 | 全量更新 8 处构造点 | 低 |
| LoopAgent 签名调整影响 swarm 测试 | P-07 回归 | 保留 BaseAgent 作为 test_support | 低 |
| H3/quinn Windows TLS 问题 | P-06 编译失败 | 优先级最低，可推迟 | 中 |
| 系统提示词 section 文本版权 | 不能直接复制 cc | 从 metacodes 适配（MIT）+ alfred 化改名 | 低 |

---

## 7. 验收标准

### 7.1 每层验收

| 层 | 验收标准 |
|---|---|
| L0 | `grep -ri "wave\|mvp" crates/` 无结果；GAP_ANALYSIS 三态与代码一致；presets 在根目录；系统提示词非空 |
| L1 | `EventSink` trait + `SqliteEventLog`；`cargo test --workspace` 0 failure；EventEnvelope 在 SSE 层可见 |
| L2 | tree-sitter 依赖编译通过；perception AST 有真实 children 层级；sandbox 拦截引号/变量/base64 绕过 |
| L3 | `SqliteMemoryEngine` roundtrip 测试；perception 冷启动恢复测试 |
| L4 | LoopAgent 执行真实任务；NoSyntaxErrorCheck 基于 tree-sitter parse |
| L5 | 越权测试通过；`refresh_from_provider` 拉取模型；H3 端点走 H3 |
| L6 | Task list 返回真实数据；watcher 多次 start/stop 无泄漏 |

### 7.2 最终验收

- `cargo build --workspace` 0 error
- `cargo test --workspace` 0 failure
- `grep -ri "wave\|mvp\|简化\|占位\|placeholder" crates/` 无结果（或全部指向 issue 编号）
- GAP_ANALYSIS.md 三态标注与代码 100% 一致
- ARCHITECTURE.md 无 MVP/Wave/Phase N 字样
- 系统提示词非空，section 从 presets 加载
- presets 在项目根目录