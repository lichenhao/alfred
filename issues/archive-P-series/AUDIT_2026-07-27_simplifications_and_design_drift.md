# alfred 代码审计报告：简化实现 / TODO 推迟 / 设计偏离

> 审计日期：2026-07-27
> 审计范围：`crates/` 全部 15 个 crate + `docs/` 设计文档对照
> 审计方法：grep 全量扫描 `TODO/简化/stub/placeholder/MVP/Wave/noop` + 逐文件源码核查 + 与 `ARCHITECTURE.md` / `TECHNICAL_DESIGN.md` 设计规格逐条对照

---

## 0. 执行摘要（TL;DR）

代码库存在**系统性"骨架先行、实质后补"问题**，且与设计文档严重脱节：

- **GAP_ANALYSIS.md 自报 52/52 全绿、0 占位、0 缺失**，但源码中至少 **30+ 处**自述为简化/占位/TODO/Wave 推迟。
- **MVP_SPEC.md 已归档**（位于 `docs/archive/`），但代码注释仍大量引用 MVP/Wave 2/Wave 3 心智模型——废弃的设计方案仍在指挥实现。
- **ARCHITECTURE.md §14.3 设计要求 LSP + tree-sitter 多语言 AST**，实际实现：
  - workspace 依赖里**根本没有 `tree-sitter` 和 `lsp-types`**
  - LSP 硬返回 `Unavailable`，diagnostics 返回空 Vec
  - AST 是按行 split + `starts_with` 字符串前缀判断，无层级
  - 符号提取只支持 Rust（8 个正则 pattern 全是 Rust 语法）
- **最严重的 3 个 crate**：`alfred-perception`、`alfred-memory`、`alfred-server`（见 §2）

**结论：当前代码是"能编译能过测试的骨架"，不是设计文档所描述的产品。测试通过≠功能正确——测试本身也是针对骨架行为写的。**

---

## 1. 问题分类总览

| 类别 | 数量 | 严重度 | 涉及 crate |
|---|---|---|---|
| A. 设计偏离（设计要求 X，实现做了 Y） | 8 | 🔴 高 | perception, sandbox, memory, infra |
| B. 自述简化/占位（代码注释自承是简化） | 22+ | 🟠 中-高 | 几乎所有 crate |
| C. TODO 推迟（明确标注 Wave 3/未来实现） | 6 | 🟡 中 | core/model, infra/net, perception |
| D. MVP 残留引用（与"废弃 MVP"指令冲突） | 5 | 🟠 中 | memory, core, sdk |
| E. GAP 报告失真（标 ✅ 实为简化） | 10+ | 🔴 高 | GAP_ANALYSIS.md 本身 |

---

## 2. 严重问题详列

### 🔴 P-01 alfred-perception：LSP/tree-sitter 完全未实现

**设计要求**（`ARCHITECTURE.md` §14.3, §4.2）：
- `alfred-perception` 依赖 `tree-sitter`, `lsp-types`
- LSP：符号/定义/引用/诊断（多语言）
- AST：tree-sitter 多语言 AST
- CallGraph：LSP + AST 合成，持久化缓存
- LSP Warming：建索引期间标记 `LspStatus::Warming`

**实际实现**：

| 能力 | 设计 | 实现 | 文件:行 |
|---|---|---|---|
| LSP 集成 | 多语言符号/定义/引用/诊断 | `lsp_status()` 硬返回 `Unavailable`；`diagnostics()` 返回空 Vec | `engine.rs:127-149` |
| AST | tree-sitter 多语言 | 按行 split + `starts_with("fn ")` 前缀判断，无层级 children | `ast.rs:1-66` |
| 符号提取 | 多语言 | 仅 Rust，8 个正则 pattern | `symbols.rs:3,21-58` |
| CallGraph | LSP+AST 合成 | 正则找 `fn`，花括号计数近似函数体，`contains` 找调用 | `callgraph.rs:1-3,44-63` |
| LSP Warming | Warming 状态 | 未实现，只有 `Unavailable` | `engine.rs:147` |
| 依赖 | tree-sitter, lsp-types | **Cargo.toml 无此二依赖**，只有 `regex` | `Cargo.toml` |

**代码自述**：
- `lib.rs:3` — `Wave 2 B4：不依赖 tree-sitter / LSP，使用正则 + 文件扫描`
- `symbols.rs:3` — `当前仅支持 Rust 语法（Wave 2 范围）。Wave 3 引入 tree-sitter 后将被替换`
- `callgraph.rs:1` — `简化实现：扫描函数定义，并在函数体内搜索函数调用`
- `callgraph.rs:3` — `函数体范围通过花括号匹配近似确定（Wave 2 简化方案）`

**影响**：感知系统是 agent "嗅觉"的核心，当前等于无嗅觉。`definitions`/`references` 靠全量扫描 + 子串匹配，误报率高、无跨语言能力。

---

### 🔴 P-02 alfred-memory：无持久化的 in-memory MVP

**设计要求**（`ARCHITECTURE.md` §6.5, §22）：
- 三通道记忆 + KG + TaskDAG + 蒸馏
- 持久化（rusqlite）
- recall 相关性门测试 + compact 投影测试

**实际实现**：
- `lib.rs:1` — `三通道记忆引擎（in-memory MVP）`
- `lib.rs:3` — `Wave 2 B3 交付：内存 HashMap 实现，不依赖 rusqlite（Wave 3 才加持久化）`
- `lib.rs:54` — `内存版记忆引擎（Wave 2 MVP，无持久化）`
- 数据结构全部 `RwLock<HashMap<...>>`，进程退出即丢失

**影响**：记忆系统名义存在但无持久化，agent 跨会话记忆能力为零。GAP_ANALYSIS 第 6-10 项全部标 ✅，但"完整实现"的判定标准显然未包含持久化。

---

### 🔴 P-03 alfred-server：多租户/Goal API/SSE 流简化

**实际实现**：
- `router.rs:87` — `简化：不验证 tenant（实际从 header 提取）` → delete_session 硬编码 `"default"`
- `router.rs:155` — `简化：返回空流（实际从 session event channel 读取）` → session_events 创建一个无人写入的 channel，永远返回空
- `router.rs:304,310` — Goal API 用 `EngineHandle.start_run 简化`，未真正走 GoalCommander + officers 编排
- `router.rs:205` — interrupt 硬编码 `"default"` tenant

**影响**：
- 多租户隔离形同虚设（delete/interrupt 不校验 tenant）
- `GET /sessions/:id/events` 端点功能缺失（永远空流）
- Goal API 未接入军团编排，GAP_ANALYSIS 第 48 项标 ✅ 不实

---

### 🟠 P-04 alfred-sandbox：无 tree-sitter AST，正则近似

**设计要求**（`ARCHITECTURE.md` §13.3, §11）：
- tree-sitter AST 分析 + dangerousPatterns + quoteContext + compoundStructure
- `alfred-sandbox` 依赖 `tree-sitter`

**实际实现**：
- `patterns.rs:4` — `不依赖 tree-sitter（B2 范围内做正则/子串级 AST 近似，tree-sitter 集成在 Wave 4 D2）`
- 用自写的 `regex_lite`（非通用 regex 引擎，仅满足内置几条 pattern）+ 子串匹配
- 无 quoteContext、无 compoundStructure 分析
- workspace 无 `tree-sitter` 依赖

**影响**：沙箱安全分析靠子串/正则，可被引号嵌套、变量拼接、base64 编码等手段绕过。GAP_ANALYSIS 第 24 项标 ✅ 并注明"bash-ast feature 为后续增强"——但设计里 AST 是核心不是增强。

---

### 🟠 P-05 alfred-core/model.rs：ModelRouter 关键能力 TODO

**实际实现**：
- `model.rs:65` — `refresh_from_provider` 直接 `Ok(())`，注释 `TODO: Wave 3 实现（调用 provider.models() 并合并）`
- `model.rs:189` — `ComplexityAssessor::LlmPrejudge` 分支直接返回 `Complexity::Moderate`，注释 `TODO: Wave 3 实现（额外 1 次 cheap LLM call）`

**影响**：模型动态发现和 LLM 预判复杂度这两个设计能力未实现，但 trait 接口已暴露，调用方无法区分"真实现"与"空操作"。

---

### 🟠 P-06 alfred-infra/net.rs：H2/H3 协议未实现

**设计要求**（`ARCHITECTURE.md` §10）：h3/quinn NetClient，支持 H3/H2/H1 协议偏好。

**实际实现**：
- `net.rs:197` — `PreferH3 => self.fetch_h1(&req).await, // TODO: H3 降级`
- `net.rs:198` — `H2Only => self.fetch_h1(&req).await, // TODO: H2`
- workspace 有 `quinn`/`h3`/`h3-quinn` 依赖，但未使用，全部走 reqwest H1

**影响**：协议偏好配置存在但不生效，H3/H2 选项是空开关。

---

### 🟠 P-07 alfred-swarm/agent.rs：BaseAgent.run 是空壳

**实际实现**：
- `agent.rs:177` — `简化：等待取消或立即完成` → `run()` 不执行任何实际工作，直接返回成功
- `agent.rs:199` — `简化：officer/commander 默认允许 read，其他 escalate` → 权限桥接靠工具名子串匹配

**影响**：`BaseAgent` 是军团编排的基础执行单元，其 `run()` 不做任何事——意味着 Goal API（P-03）即使用了 GoalCommander，officer 也不会真正执行任务。

---

### 🟡 P-08 alfred-tools/exec.rs：Task 工具 placeholder

**实际实现**：
- `exec.rs:239` — `"list" => "tasks listed (placeholder)".to_string()`
- `exec.rs:61` — `解析命令为 CommandSpec（简化：用 sh -c）`

**影响**：Task 工具的 list 动作返回占位文本，不查询真实任务状态。GAP_ANALYSIS 第 33 项"15 个内置工具 ✅"判定失真。

---

### 🟡 P-09 alfred-verification：LLM Judge 占位 + NoSyntaxError 启发式

**实际实现**：
- `engine.rs:10` — `LLM Judge：当前为 advisory-only 占位实现（不实际调用 LLM）`
- `checks.rs:153` — `Wave 2 B5 不依赖 tree-sitter / LSP，采用轻量启发式` → NoSyntaxErrorCheck 靠扫描 `error[` 子串 + 括号计数

**影响**：LLM Judge 是设计中的 advisory 证据源，当前完全缺席。语法检查靠子串匹配，无法真正判断语法正确性。

---

### 🟡 P-10 alfred-extensions/loader.rs：watcher 泄漏

**实际实现**：
- `loader.rs:232-234` — `简化：泄漏 watcher 以保持运行` + `std::mem::forget(watcher)`
- `loader.rs:220` — `简化：全量重扫`（Remove 事件）

**影响**：每次热加载都泄漏一个 watcher，长期运行内存增长。GAP_ANALYSIS 第 44 项"热加载/卸载 ✅"未提及此缺陷。

---

### 🔴 P-11 GAP_ANALYSIS.md 报告失真

GAP_ANALYSIS.md 自报 `52 ✅ / 0 ⚠️ / 0 ❌`，但交叉核对至少以下项与代码自述矛盾：

| GAP 项 | GAP 标注 | 代码实际 | 对应 issue |
|---|---|---|---|
| 6-10 (记忆) | ✅ 完整 | in-memory MVP，无持久化 | P-02 |
| 17-20 (验证) | ✅ 完整 | LLM Judge 占位，NoSyntaxError 启发式 | P-09 |
| 24 (危险模式 AST) | ✅ 完整 | 正则近似，无 tree-sitter | P-04 |
| 33 (15 工具) | ✅ 完整 | Task list placeholder | P-08 |
| 44 (热加载) | ✅ 完整 | watcher 泄漏 | P-10 |
| 47 (多租户) | ✅ 完整 | delete/interrupt 硬编码 default | P-03 |
| 48 (Goal API) | ✅ 完整 | 未接 GoalCommander | P-03, P-07 |

**最关键的 5 个需补完项**部分（GAP 文末）甚至自相矛盾：第 1 项 Compact 标 ❌，但正文第 4 项 Compact 标 ✅——同一文档内不一致。

---

## 3. MVP 残留引用问题

用户明确指示"废弃 MVP 版本的设计方案"，但代码仍以 MVP 心智模型组织：

| 文件:行 | 残留内容 | 处理建议 |
|---|---|---|
| `alfred-memory/src/lib.rs:1,3,54` | `in-memory MVP` / `Wave 2 B3` / `Wave 3 才加持久化` | 删除 MVP/Wave 字样，持久化作为明确 TODO 登记 |
| `alfred-core/src/memory.rs:75` | `Noop 实现（MVP / 精简部署用）` | 改为 `精简部署用 Noop`，去除 MVP |
| `alfred-core/src/model.rs:65,189` | `TODO: Wave 3 实现` | 改为 `TODO: 实现，见 issues/P-05` |
| `alfred-perception/src/lib.rs:3` | `Wave 2 B4` | 删除 Wave 字样 |
| `alfred-sandbox/src/patterns.rs:4` | `tree-sitter 集成在 Wave 4 D2` | 改为 `tree-sitter 集成见 issues/P-04` |

**根因**：`SWARM_DEV_PLAN.md` 把开发切成 Wave 0-7，本质是 MVP_SPEC 的"先骨架后补完"思路换皮。MVP_SPEC 虽归档，但 Wave 计划仍在执行轨迹里。

---

## 4. 修复方案

### 4.1 优先级排序

| 优先级 | Issue | 理由 |
|---|---|---|
| P0 | P-01 perception tree-sitter+LSP | 感知是 agent 核心能力，当前等于无嗅觉 |
| P0 | P-11 GAP 报告失真 | 决策依据错误，阻碍正确排期 |
| P1 | P-02 memory 持久化 | 跨会话记忆缺失 |
| P1 | P-04 sandbox tree-sitter | 安全分析可被绕过 |
| P1 | P-07 swarm BaseAgent.run 空壳 | 军团编排不真正执行 |
| P2 | P-03 server 多租户/Goal/SSE | 服务化能力缺失 |
| P2 | P-05 model router TODO | 模型动态发现缺失 |
| P2 | P-06 net H2/H3 | 协议偏好空开关 |
| P2 | P-09 verification LLM Judge | advisory 证据源缺失 |
| P3 | P-08 task placeholder | 单一动作占位 |
| P3 | P-10 watcher 泄漏 | 长期运行才暴露 |
| P3 | MVP/Wave 注释清理 | 不影响功能，但影响心智模型一致性 |

### 4.2 P-01 perception 改造方案（P0）

**目标**：引入 tree-sitter + 至少 Rust/Python/TypeScript 三语法；接入 LSP 客户端。

**步骤**：

1. **依赖引入**
   - `Cargo.toml` `[workspace.dependencies]` 增加：
     - `tree-sitter = "0.22"`
     - `tree-sitter-rust`, `tree-sitter-python`, `tree-sitter-typescript`
     - `lsp-types = "0.95"`
     - `tower-lsp = "0.20"`（若需自建 server）或仅用 `lsp-types` + 手写 client
   - `crates/alfred-perception/Cargo.toml` 引入上述依赖

2. **AST 重写**（`ast.rs`）
   - 删除按行 split 实现
   - `build_ast(path)` → 按文件扩展名选 grammar → `tree_sitter::Parser::parse` → 递归遍历 AST 节点生成 `AstNode` 树（保留 `kind/text/children/start_line/end_line`）
   - 多语言分发：`.rs → rust`, `.py → python`, `.ts/.tsx → typescript`

3. **符号提取重写**（`symbols.rs`）
   - 删除 8 个正则 pattern
   - 基于 tree-sitter AST 的 query（`tree_sitter::Query`）：每个语言一套 symbol query（function/struct/enum/trait/module/const/type/macro 对应 Rust，def/class 对应 Python 等）
   - `extract_symbols` → parse → query captures → 映射到 `Symbol`

4. **CallGraph 重写**（`callgraph.rs`）
   - 删除花括号匹配 + `contains` 调用搜索
   - 基于 AST：遍历 function 定义节点，在其 body 子树中查找 call_expression 节点
   - 跨文件：先全量扫描建立 symbol 表，再解析调用边的 callee

5. **LSP 集成**（新增 `lsp.rs`）
   - `LspStatus::Warming` → 启动后台索引时设置
   - `lsp_status()` 返回实时状态
   - `diagnostics()` → 若 LSP Ready，查询缓存；否则降级到 AST 级启发式
   - `definitions`/`references` → 优先走 LSP，降级走 AST 符号表
   - 首版可只做 AST 降级路径，LSP 作为 feature flag

6. **测试**
   - 现有 `callgraph.rs` 测试改为基于真实 AST
   - 新增多语言符号提取测试（Rust/Python/TS 各一例）
   - 新增 AST 层级结构断言测试

**验收**：
- `cargo test -p alfred-perception` 全绿
- 符号提取能正确识别 Python `def`/`class` 和 TS `function`/`interface`
- AST 有真实 children 层级（非按行叶子节点）

### 4.3 P-11 GAP 报告修正方案（P0）

**目标**：让 GAP_ANALYSIS.md 反映真实状态。

**步骤**：
1. 引入三态标注：`✅ 完整` / `🟡 骨架` / `🔴 占位`
2. 对照本审计报告 §2 逐项修正
3. 文末"最关键的 5 个需补完项"与正文合并，消除自相矛盾
4. 删除 `0 ⚠️ / 0 ❌` 汇总行，改为真实计数

### 4.4 P-02 memory 持久化方案（P1）

1. 引入 `rusqlite`（workspace 已有）
2. 新建 `SqliteMemoryEngine` 实现 `MemoryEngine` trait
3. 三通道各自建表：`auto_mem` / `kg_entities` / `kg_relations` / `dags` / `task_index`
4. `InMemoryMemoryEngine` 保留为测试/精简部署用，明确标注
5. 删除 `MVP`/`Wave 3` 注释

### 4.5 P-04 sandbox tree-sitter 方案（P1）

1. 引入 `tree-sitter-bash`（及 `tree-sitter-powershell` 若需）
2. `patterns.rs` 新增 `ast_analyze` 入口：parse 命令 → 遍历 AST → 检测 quoteContext / compoundStructure
3. 现有 `dangerousPatterns` 保留作为快速预筛，AST 作为精确判定层
4. 删除 `regex_lite`（改用 `regex` crate 或直接 AST）

### 4.6 P-07 swarm BaseAgent.run 方案（P1）

1. `BaseAgent::run` 应真正调用 `caps` 里的 AgentLoop 或至少执行 `tools` 完成一个最小任务
2. 若 BaseAgent 定位是测试桩，应移到 `test_support.rs` 并明确标注
3. `handle_permission_request` 的子串匹配改为基于 `tool.is_read_only` 属性判定

### 4.7 注释清理方案（P3）

全局替换规则：
- `Wave 2` / `Wave 3` / `Wave 4` / `MVP` → 删除或改为 `TODO: 见 issues/P-XX`
- `简化：` → `TODO(简化): 见 issues/P-XX` 或直接实现
- `占位` / `placeholder` → `TODO(占位): 见 issues/P-XX`

---

## 5. 执行建议

**阶段一（立即）**：
- 修正 GAP_ANALYSIS.md（P-11），建立真实基线
- 清理 MVP/Wave 注释（P3），消除心智模型污染

**阶段二（短期）**：
- P-01 perception tree-sitter 改造（最大单项工作量）
- P-04 sandbox tree-sitter 改造（可与 P-01 并行，grammar 不同）

**阶段三（中期）**：
- P-02 memory 持久化
- P-07 swarm BaseAgent 实质化
- P-03 server 多租户/Goal/SSE 修正

**阶段四（长期）**：
- P-05 model router / P-06 net H2H3 / P-09 LLM Judge
- P-08 task placeholder / P-10 watcher 泄漏

---

## 6. 方法论说明

本报告所有结论均有源码行号佐证，可通过 `grep` 复验。关键证据文件：
- `crates/alfred-perception/src/{lib,engine,ast,symbols,callgraph}.rs`
- `crates/alfred-memory/src/lib.rs`
- `crates/alfred-sandbox/src/patterns.rs`
- `crates/alfred-server/src/router.rs`
- `crates/alfred-core/src/model.rs`
- `crates/alfred-infra/src/net.rs`
- `crates/alfred-swarm/src/agent.rs`
- `Cargo.toml`（workspace 依赖清单）
- `docs/GAP_ANALYSIS.md`、`docs/ARCHITECTURE.md`、`docs/archive/MVP_SPEC.md`、`docs/SWARM_DEV_PLAN.md`

测试通过率不作为完整性判据——当前测试针对骨架行为编写，骨架能过测试但不代表功能正确。