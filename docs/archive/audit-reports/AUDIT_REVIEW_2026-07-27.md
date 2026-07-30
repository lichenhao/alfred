# alfred 全面审计 Review — 严重偏离点确认 + 修复计划

> 审计日期：2026-07-27
> 审计范围：`issues/` 12 个 issue + `docs/ARCHITECTURE.md` 设计规格 + 全部 15 crate 源码
> 审计方法：逐条核对 issues 描述与当前代码、交叉验证 ARCHITECTURE.md 设计要求、确认修复方案可行性

---

## 1. Issues 确认结果

### 1.1 确认状态总览

| Issue | 优先级 | 描述准确性 | 当前代码状态 | 需修复 |
|---|---|---|---|---|
| P-01 | P0 | ✅ 准确 | 仍为正则+按行split，无 tree-sitter | ✅ |
| P-02 | P1 | ✅ 准确 | 仍为 in-memory HashMap，无持久化 | ✅ |
| P-03 | P2 | ⚠️ 部分已修 | Goal API 已接入 GoalCommander；多租户硬编码 default 仍在；session_events 仍空 | ✅ 部分 |
| P-04 | P1 | ✅ 准确 | 仍为 regex_lite + 子串匹配，无 tree-sitter | ✅ |
| P-05 | P2 | ✅ 准确 | refresh_from_provider + LlmPrejudge 仍为空 | ✅ |
| P-06 | P2 | ✅ 准确 | H2/H3 仍降级 H1，protocol 硬编码 h1.1 | ✅ |
| P-07 | P1 | ⚠️ 部分已修 | run() 已改为执行 caps.shell；但权限桥接仍用 contains() 子串匹配 | ✅ 部分 |
| P-08 | P3 | ✅ 准确 | Task list 仍返回 placeholder | ✅ |
| P-09 | P2 | ✅ 准确 | LLM Judge 仍占位；NoSyntaxError 仍子串扫描 | ✅ |
| P-10 | P3 | ✅ 准确 | watcher 仍 mem::forget 泄漏 | ✅ |
| P-11 | P0 | ✅ 准确 | GAP_ANALYSIS 仍自报 52✅/0⚠️/0❌，自相矛盾仍在 | ✅ |
| P-12 | P3 | ✅ 准确 | MVP/Wave 注释遍布 8+ 文件 | ✅ |

### 1.2 已部分修复但需继续的项

**P-03（部分修）**：
- ✅ `create_goal` 已接入 GoalCommander + BaseAgent officer（上一轮修复）
- ❌ `delete_session` 硬编码 `"default"` tenant（`router.rs:100`）
- ❌ `interrupt` 硬编码 `"default"` tenant（`router.rs:216`）
- ❌ `continue_session` 硬编码 `"default"` tenant（`router.rs:280`）
- ❌ `session_events` 创建无人写入的空 channel（`router.rs:166-171`）

**P-07（部分修）**：
- ✅ `run()` 已改为读取 battlefield 消息 + 通过 caps.shell 执行（上一轮修复）
- ❌ `handle_permission_request` 仍用 `tool_name.contains("Read")` 子串匹配（`agent.rs:279`）
- ⚠️ `run()` 实质化方式简陋：仅执行 `echo` 命令，非真正 AgentLoop 调用

---

## 2. Issues 之外发现的新偏离点

### 2.1 🔴 AgentEvent envelope 未在 SSE 层使用

**问题**：上一轮添加了 `EventEnvelope` 结构体（含 id/turn_index/trace_id/timestamp/type），但 `emit()` 方法内部构造 envelope 后仍只发送 `payload`（`agent_loop.rs:1010` `self.event_tx.try_send(Ok(envelope.payload))`）。SSE 消费者收到的仍是裸 AgentEvent，envelope 元数据被丢弃。

**影响**：SSE 事件流缺少关联元数据，客户端无法按 trace_id/turn_index 关联事件。

**修复**：要么将 `AgentStream` 的 Item 类型改为 `EventEnvelope`，要么在 SSE 层（router.rs send_message）附加 envelope 元数据。

### 2.2 🟠 goal_events SSE 流设计缺陷

**问题**：`create_goal` 使用 `mpsc::Sender<AgentEvent>` 推送事件到 `goal_channels`，但 `goal_events` 端点创建独立的 `mpsc::channel` 且不订阅 goal 的 event_tx。goal task 推送的事件无法到达 SSE 客户端。

**影响**：`GET /goals/:id/events` 永远返回空流，与 P-03 中 session_events 同类问题。

**修复**：改用 `broadcast::Sender<AgentEvent>` 使多个消费者（goal task + SSE 端点）能同时接收。

### 2.3 🟠 BaseAgent.run 的 echo 命令在 Windows 不可用

**问题**：上一轮修复让 BaseAgent.run 通过 `caps.shell.execute` 执行 `echo` 命令，但 `echo` 在 Windows PowerShell 中是 `Write-Output`，且 `CommandSpec` 无 env/cwd 字段，跨平台兼容性存疑。

**影响**：Windows 环境下 swarm agent 执行可能失败。

**修复**：BaseAgent.run 应真正调用 AgentLoop（通过 caps 获取 provider/tools/router），而非直接 shell echo。

### 2.4 🟡 ARCHITECTURE.md 设计要求与 workspace 依赖差距

**问题**：ARCHITECTURE.md §4 依赖图明确列出 `tree-sitter` 和 `lsp-types` 作为 alfred-perception 的依赖，但 workspace Cargo.toml 中两者均不存在。`tree-sitter-bash`/`tree-sitter-powershell` 也不在。

**影响**：P-01 和 P-04 修复的前置条件。

### 2.5 🟡 SWARM_DEV_PLAN.md 仍是 Wave 心智模型

**问题**：`docs/SWARM_DEV_PLAN.md` 把开发切成 Wave 0-7，注释里大量 "Wave 2 B3/B4/B5" 引用此文档。用户明确要求废弃 MVP，但 Wave 切分本质是"先骨架后补完"的 MVP 换皮。

**影响**：P-12 注释清理的前置——需先决定 SWARM_DEV_PLAN 归档还是保留。

---

## 3. 修复方案确认

### 3.1 P-01 perception tree-sitter 改造（P0，确认可行）

**方案确认**：
1. workspace Cargo.toml 添加 `tree-sitter = "0.22"` + `tree-sitter-rust/python/typescript` + `lsp-types = "0.95"`
2. `ast.rs` 重写：按文件扩展名选 grammar → `Parser::parse` → 递归遍历生成 `AstNode` 树
3. `symbols.rs` 重写：用 tree-sitter Query 替换 8 个正则
4. `callgraph.rs` 重写：基于 AST function body 子树查 call_expression
5. `engine.rs` LSP：首版只做 AST 降级，LSP 作为 feature flag（`lsp` feature）
6. 删除 `lib.rs:3` Wave 注释

**风险**：
- tree-sitter grammar crate 的版本兼容性（0.22 vs 0.25）
- Windows MSVC 编译 tree-sitter C 代码可能需要 cc crate
- 工作量大（~3-4 小时），是单项最大工作量

**并行机会**：与 P-04（sandbox tree-sitter）可并行，grammar 不同。

### 3.2 P-04 sandbox tree-sitter 改造（P1，确认可行）

**方案确认**：
1. workspace Cargo.toml 添加 `tree-sitter-bash`（+ `tree-sitter-powershell` 可选）
2. `patterns.rs` 新增 `ast_analyze`：parse 命令 → 遍历 AST → 检测 quoteContext / compoundStructure
3. `dangerousPatterns` 保留作为快速预筛
4. 删除 `regex_lite`（自写的非通用 regex 引擎）
5. 新增绕过测试（引号嵌套/变量拼接/base64/子shell）

**风险**：
- tree-sitter-bash 对 PowerShell 语法不支持（需 tree-sitter-powershell，但该 crate 不稳定）
- 建议：bash 走 tree-sitter，PowerShell 保留正则降级

### 3.3 P-02 memory 持久化（P1，确认可行）

**方案确认**：
1. workspace 已有 `rusqlite = { version = "0.31", features = ["bundled"] }`
2. 新建 `SqliteMemoryEngine` 实现 `MemoryEngine` trait
3. 建表：`auto_mem(id, kind, content, metadata, scope, created_at)` / `kg_entities(id, kind, content, metadata, created_at, hit_count)` / `kg_relations(from_id, to_id, kind)` / `dags(dag_id, root_task_id, nodes_json)` / `task_index(task_id, dag_id, step_index, status, deps_json)`
4. `InMemoryMemoryEngine` 保留为测试用，删除 MVP/Wave 注释
5. `AlfredBuilder` 默认装配 `SqliteMemoryEngine`

**风险**：SQLite 连接不能跨 await（Send 问题），需用 `tokio::task::spawn_blocking` 包装。

### 3.4 P-07 swarm agent 实质化（P1，需调整）

**当前状态**：run() 已改为执行 caps.shell echo，但方式简陋。

**修正方案**：
1. 新增 `LoopAgent` 结构体，包装 `AgentLoop::run`，作为生产用 SwarmAgent 实现
2. `BaseAgent` 保留为测试桩，移到 `test_support.rs`（或明确标注 `#[cfg(test)]`）
3. `handle_permission_request` 改为基于 `tool.is_read_only` 属性判定（需 ToolRegistry 传入）
4. 删除 `contains("Read")` 子串匹配

**风险**：LoopAgent 需要 provider/tools/router，SwarmAgent::run 签名需调整或通过 caps 传入。

### 3.5 P-03 server 多租户/SSE 修正（P2，部分已修）

**剩余修复**：
1. 从 request header 提取 `X-Tenant-Id`，所有端点统一校验
2. `delete_session`/`interrupt`/`continue_session` 用 header tenant 替换硬编码 `"default"`
3. `session_events`：从 SessionManager 获取 session 的 event_tx，转 SSE
4. `goal_events`：改用 `broadcast::Sender` 替换 `mpsc::Sender`

### 3.6 P-05 model router TODO（P2，确认可行）

**方案**：
1. `refresh_from_provider`：调用 `Provider::models()`（trait 方法已存在），合并去重写入 catalog
2. `LlmPrejudge`：用 cheap model 做一次单次调用判定复杂度
3. 若暂不实现，返回 `Err` 而非静默 `Ok`

### 3.7 P-06 net H2/H3（P2，确认可行但低优先）

**方案**：
1. 实现 `fetch_h3`：用 `quinn` + `h3-quinn`（workspace 已有依赖）
2. 实现 `fetch_h2`：用 reqwest 的 H2 支持
3. `PreferH3`：先 H3，失败降级 H2，再降级 H1
4. 若暂不实现，在 `ProtocolPreference` 文档标注降级行为

### 3.8 P-09 verification LLM Judge（P2，依赖 P-01）

**方案**：
1. LLM Judge：接入 `Provider`，用 cheap model 判定 evidence
2. NoSyntaxErrorCheck：依赖 P-01 的 tree-sitter AST，parse 成功即 pass
3. 删除占位注释

**依赖**：P-01 必须先完成（NoSyntaxErrorCheck 需要 AST）。

### 3.9 P-08 task placeholder（P3，依赖 P-02）

**方案**：
1. Task 工具接入 `MemoryEngine` 的 TaskDAG
2. `list` 查询 `task_frontier`，`create`/`update` 调用 `task_commit_dag`/`task_update`

**依赖**：P-02（memory 持久化）使 TaskDAG 跨会话可用。

### 3.10 P-10 watcher 泄漏（P3，确认可行）

**方案**：
1. watcher 保存到 `watch_handles`（已有字段，当前存的是 PathBuf，改为存 watcher）
2. 提供 `stop_hot_reload` 方法 drop watcher
3. Remove 事件改为路径匹配移除，不全量重扫

### 3.11 P-11 GAP_ANALYSIS 修正（P0，无依赖）

**方案**：
1. 引入三态标注：✅ 完整 / 🟡 骨架 / 🔴 占位
2. 逐项修正，消除自相矛盾（Compact 第 4 项 ✅ vs 文末 ❌）
3. 删除 `0 ⚠️ / 0 ❌` 汇总，改为真实计数

### 3.12 P-12 MVP/Wave 注释清理（P3，无依赖）

**方案**：
1. 全局替换 `Wave 2/3/4` / `MVP` → `TODO: 见 issues/P-XX` 或删除
2. 评估 `SWARM_DEV_PLAN.md` 归档

---

## 4. 修复执行计划

### 阶段一：基线修正（无依赖，立即执行）

| 任务 | Issue | 工时 | 并行度 |
|---|---|---|---|
| GAP_ANALYSIS 三态修正 | P-11 | 0.5h | 独立 |
| MVP/Wave 注释清理 | P-12 | 0.5h | 独立 |
| AgentEvent envelope SSE 层接入 | 新发现 #2.1 | 0.5h | 独立 |

### 阶段二：tree-sitter 改造（最大工作量，可并行）

| 任务 | Issue | 工时 | 并行度 |
|---|---|---|---|
| workspace 添加 tree-sitter 依赖 | P-01/P-04 前置 | 0.5h | 独立 |
| perception AST+symbols+callgraph 重写 | P-01 | 3h | 与 P-04 并行 |
| sandbox AST 安全分析 | P-04 | 2h | 与 P-01 并行 |

### 阶段三：核心能力补完

| 任务 | Issue | 工时 | 依赖 |
|---|---|---|---|
| memory SqliteMemoryEngine | P-02 | 2h | 独立 |
| swarm LoopAgent + 权限桥接修正 | P-07 | 1.5h | 独立 |
| server 多租户 + session_events + goal_events | P-03 | 1.5h | 依赖 P-07 |

### 阶段四：设计能力补完

| 任务 | Issue | 工时 | 依赖 |
|---|---|---|---|
| model router refresh + LlmPrejudge | P-05 | 1h | 独立 |
| verification LLM Judge + NoSyntaxError | P-09 | 1.5h | 依赖 P-01 |
| net H2/H3 实现 | P-06 | 2h | 独立 |

### 阶段五：收尾清理

| 任务 | Issue | 工时 | 依赖 |
|---|---|---|---|
| Task 工具接入 TaskDAG | P-08 | 0.5h | 依赖 P-02 |
| extension watcher 修复 | P-10 | 0.5h | 独立 |

### 依赖关系图

```
阶段一（基线）────────────────────────────────────────────
  P-11 ──┐
  P-12 ──┤
  #2.1 ──┘
           ↓
阶段二（tree-sitter）────────────────────────────────────
  deps ──→ P-01 (perception) ──┐
         └→ P-04 (sandbox)   ──┘
                                 ↓
阶段三（核心能力）────────────────────────────────────────
  P-02 (memory) ──────────────┐
  P-07 (swarm agent) ─────────┤
                               ↓
  P-03 (server) ──────────────┘
                                 ↓
阶段四（设计能力）────────────────────────────────────────
  P-05 (model router) ────── 独立
  P-09 (verification) ────── 依赖 P-01
  P-06 (net H2/H3) ──────── 独立
                                 ↓
阶段五（收尾）────────────────────────────────────────────
  P-08 (task tool) ──────── 依赖 P-02
  P-10 (watcher) ────────── 独立
```

---

## 5. 风险评估

| 风险 | 影响 | 缓解 |
|---|---|---|
| tree-sitter C 代码在 Windows MSVC 编译失败 | P-01/P-04 阻塞 | 使用 `bundled` feature，提前验证编译 |
| tree-sitter grammar 版本不兼容 | AST parse 失败 | 锁定 tree-sitter 0.22 + 兼容 grammar 版本 |
| SQLite Send 问题 | P-02 编译失败 | 用 `spawn_blocking` 包装所有 SQLite 操作 |
| LoopAgent 签名调整影响 swarm 测试 | P-07 回归 | 保留 BaseAgent 作为 test_support，新增 LoopAgent |
| H3/quinn 在 Windows 上 quinn TLS 问题 | P-06 编译失败 | 优先级最低，可推迟 |
| 工作量总计 ~16h | 排期压力 | 阶段二可多 agent 并行，阶段三/四独立项可并行 |

---

## 6. 验收标准

每个 issue 修复后需满足：
1. `cargo build --workspace` 0 error
2. `cargo test --workspace` 0 failure
3. `grep -ri "wave\|mvp" crates/` 无结果（或全部指向 issue 编号）
4. 对应 issue 的验收标准全部满足
5. GAP_ANALYSIS.md 中对应项从 ✅ 改为真实状态

最终目标：GAP_ANALYSIS.md 三态标注与代码实际状态 100% 一致，无自相矛盾。