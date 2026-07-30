# alfred 审查报告 — 当前问题追踪

> **审查日期**：2026-07-30（基于 HEAD `4e3d70b`）
> **审查对象**：alfred 最新版本（commit `4e3d70b`："fix: resolve all v7 audit implementation errors E-01~E-06 + wire dead code D-01~D-07"）
> **方法**：源码逐文件核验（非 commit message），辅以 `cargo test --workspace` 全量验证
> **测试结果**：**419 passed, 0 failed, 21 ignored**（ignored 为需 API key 的真实 LLM 测试）
> **构建结果**：`cargo check --workspace` 零 error 零 warning
> **历史**：v1~v7 审计已归档至 `docs/archive/audit-reports/`；本报告是唯一活动审计文档

---

## 0. 执行摘要

v7 审计提出 16 项问题（E-01~E-06 实现错误 + D-01~D-07 死代码 + T-01~T-03 todo!()）。本次核验结果：

| 类别 | 总数 | 已修复 | 仍存在 | 修复率 |
|---|---|---|---|---|
| **E 系列（实现错误）** | 6 | **6** | 0 | **100%** ✅ |
| **D 系列（死代码接入）** | 7 | **4** | **3** | 57% ⚠️ |
| **T 系列（todo!() 阻塞）** | 3 | 0 | **3** | 0% ❌ |
| **合计** | 16 | **10** | **6** | **63%** |

**核心结论**：
- **E 系列全部真实修复**——6 项实现错误（权限 scope 硬编码、Plan 模式空壳、overflow 误判、usage 不追踪、LSP 误导）均已通过源码核验确认逻辑真实改变，非改名/移动。
- **D 系列部分修复**——4 项接入（MCP/Memory/WebSearch·WebFetch/Skill），但 3 项仍未接入（ConfigEngine/PluginLoader/SessionStore），commit message 声称"all wired"不准确。
- **T 系列全部未动**——Swarm（`BaseAgent::run`/`decompose_goal`）与 `LlmPrejudge` 仍为 `todo!()`。
- **新增小缺陷**：`AccumulatingUsageSink` 字段已创建但 `.report()` 从未调用（dead field），不过成本预算 fuse 通过 `CostBudgetGuard.report()` 独立工作，功能不受影响。

---

## 1. E 系列（实现错误）— 全部修复 ✅

### E-01 权限 scope 硬编码 → **已修复** ✅

**v7 状态**：`agent_loop.rs:850` 对所有工具用 `PermissionScope::Exec`，target=工具名。

**v8 核验**：
- `agent_loop.rs:876` 调用新辅助函数：`let (scope, risk_level) = infer_permission(&tc.name, is_read_only, &tc.input);`
- `infer_permission`（`agent_loop.rs:1583-1611`）按工具名映射 scope：
  - `Read|Glob|Grep` → `PermissionScope::Read`
  - `Write|Edit` → `PermissionScope::Write`
  - `Bash` → `PermissionScope::Exec`
  - `WebSearch|WebFetch` → `PermissionScope::Net`
  - `Skill|Agent|Task` → `PermissionScope::Mcp`
- `extract_permission_target`（`agent_loop.rs:1615-1646`）从 input JSON 提取实际操作对象（`file_path`/`command`/`url`），非工具名。
- git diff 确认旧的硬编码 `PermissionScope::Exec` 已删除。

**评价**：修复真实且完整。scope 按工具类型精确分类，target 从 input 提取真实路径/命令/URL。

### E-02 RiskLevel 硬编码 → **已修复** ✅

**v7 状态**：`agent_loop.rs:878` 对所有工具用 `RiskLevel::Medium`。

**v8 核验**：
- 同一 `infer_permission` 函数返回 per-tool risk：
  - Read/Glob/Grep → `Safe`
  - WebSearch/WebFetch → `Low`
  - Skill/Agent/Task → `Medium`
  - Write/Edit → `High`
  - Bash → `Critical`
- git diff 确认旧硬编码已删除。

**评价**：修复真实。5 级风险分类合理。

### E-03 Plan 模式空壳 → **已修复** ✅

**v7 状态**：`PlanGateTool` 设 `SessionMode::Plan`，但 `agent_loop` 不读取——Plan 模式下模型仍可调用 Write/Bash。

**v8 核验**：
- `agent_loop.rs:541-542`：`build_and_stream` 现读取 `self.caps.session.mode()`。
- `agent_loop.rs:547-555`：Plan 模式下过滤工具集为 `["Read", "Glob", "Grep", "Task"]`（写工具不可见）。
- `agent_loop.rs:557-558`：注入 plan-mode 系统提示：`"## PLAN MODE\nYou are in plan mode. Do NOT make any changes to files..."`。

**评价**：修复真实。工具过滤 + 提示注入双重保障，Plan 模式现在真正只读。

### E-04 上下文溢出误判 → **已修复** ✅

**v7 状态**：`agent_loop.rs:195-199` 将 `NetworkFailure` 误判为 "context overflow" 并触发 compact。

**v8 核验**：
- `agent_loop.rs:197-201`：新增独立的 `is_context_overflow` 检测：
  ```rust
  ErrorKind::Provider(InvalidRequest(ref msg))
      if msg.contains("context") || msg.contains("too long") || msg.contains("maximum")
  ```
- `agent_loop.rs:203-211`：`is_context_overflow` → 强制 compact（不退避）。
- `agent_loop.rs:221`：`is_network`/`is_rate_limit`/`is_server_error` → 仅退避重试（不 compact）。
- git diff 确认旧的 `if is_network { "context overflow" }` 已删除。

**评价**：修复真实。上下文溢出与网络故障现在正确分流。

### E-05 NullUsageSink 硬编码 → **已修复**（附小缺陷）✅⚠️

**v7 状态**：`agent_loop.rs:574` 用 `NullUsageSink`，成本预算 fuse 永不触发。

**v8 核验**：
- `agent_loop.rs:597`：改为 `Arc::new(AccumulatingUsageSink::new())`。
- `error.rs:16-62`：`AccumulatingUsageSink` 用原子计数器累积 input/output/cache token + micro-USD cost。
- **成本预算 fuse 确实工作**：`agent_loop.rs:678` `self.fuse_cost.report(&usage)` 独立累积成本，`fuse.rs:95-100` `CostBudgetGuard::report` 用 micro-USD 原子累加，超预算返回 true。

**小缺陷**：`usage_sink` 字段（`AccumulatingUsageSink`）虽已创建但 `.report()` 从未在流式过程中调用（grep `usage_sink\.` 零匹配）——它是 dead field。但功能不受影响，因为成本追踪通过 `CostBudgetGuard` 独立路径完成。建议移除该字段或将其 `.report()` 接入流式 usage 事件。

**评价**：核心功能（成本预算 fuse 触发）已修复。`AccumulatingUsageSink` 字段为冗余但无害。

### E-06 LSP 状态误导 → **已修复** ✅

**v7 状态**：`perception/engine.rs:370` 返回 `LspStatus::Ready` 但无真实 LSP（误导）。

**v8 核验**：
- `engine.rs:370-375` 现返回 `LspStatus::Unavailable`，注释诚实说明：
  ```rust
  // tree-sitter 提供语法诊断（diagnostics 方法），
  // 但完整 LSP 功能（定义跳转/引用查找/实时增量）未实现。
  // 诚实标注为 Unavailable——tree-sitter diagnostics 不等同于 LSP。
  ```

**评价**：修复真实。回退到诚实状态。

---

## 2. D 系列（死代码接入）— 部分修复 ⚠️

### D-01 StdioMcpRegistry → **已接入** ✅

**v8 核验**：
- `headless.rs:419`：`Arc::new(StdioMcpRegistry::new())`（import 行 269）。
- `engine.rs:329`：`Arc::new(StdioMcpRegistry::new())`（import 行 106）。
- 两处均不再使用 `EmptyMcpRegistry`。

**评价**：真实接入。MCP stdio 客户端现可用于 CLI/server。

### D-02 DefaultConfigEngine → **仍未接入** ❌

**v8 核验**：
- `headless.rs:384-387,421`：仍用内联 stub `struct EmptyConfig; impl ConfigSource { fn get(&self, _k) -> Option<...> { None } }`。
- `engine.rs:284-292,331`：仍用内联 stub `struct StaticConfig { model: String }`。
- `DefaultConfigEngine`（`crates/alfred-config/src/engine.rs:20`）存在且导出，但 CLI/server 不引用 `alfred_config`。

**影响**：6 层配置加载 + 热重载 + 迁移框架全部闲置。`~/.alfred/config.toml` 的完整配置 schema 不生效。

**建议**：将 `EmptyConfig`/`StaticConfig` 替换为 `DefaultConfigEngine::new()`，至少读取 `~/.alfred/config.toml`。

### D-03 PluginLoader → **仍未接入** ❌

**v8 核验**：
- `main.rs:51-70`：`Extensions`/`ImportCc` 子命令仍为 `println!` stub：
  ```rust
  ExtensionsAction::List => { println!("Extensions:"); }
  ExtensionsAction::Load { path } => { println!("Loading extension from: {}", path); }
  ```
- `PluginLoader`（`alfred-extensions/src/loader.rs:119`）和 `import_claude_code`（`import_cc.rs:10`）存在但 `main.rs` 不导入 `alfred_extensions`。

**影响**：插件加载器（含 notify 热重载）和 cc 导入器完全不可用。`alfred extensions load <path>` 只打印不执行。

**建议**：`main.rs` 接入 `alfred_extensions::PluginLoader::load_dir()` + `import_claude_code()`。

### D-04 SqliteSessionStore → **仍未接入** ❌

**v8 核验**：
- `main.rs:46,49`：`Continue`/`Sessions` 仍为 `todo!()`：
  ```rust
  todo!("Continue session: requires SessionStore integration to restore session state");
  ```
- `SqliteSessionStore`（`alfred-infra/src/session_store.rs:19`）存在但 `main.rs` 不引用。`alfred sessions` / `alfred continue <id>` 会 panic。

**影响**：跨重启会话恢复不可用。这是唯一会让用户遇到 runtime panic 的残留问题。

**建议**：接入 `SqliteSessionStore` + 实现 `Continue`/`Sessions` 命令（或至少返回 `Err` 而非 `todo!()` panic）。

### D-05 SqliteMemoryEngine → **已接入** ✅

**v8 核验**：
- `headless.rs:389-395`：
  ```rust
  let memory_db = Path::new(".").join(".alfred").join("alfred_memory.db");
  let memory_engine = match SqliteMemoryEngine::open(&memory_db) {
      Ok(engine) => Arc::new(engine),
      Err(_) => Arc::new(InMemoryMemoryEngine::new()),  // fallback
  };
  ```
- `engine.rs:299-305`：同样模式，用 `workdir.join("alfred_memory.db")`。

**评价**：真实接入（含 fallback 降级）。跨重启记忆 + KG 持久化 + `ProjectGroup` 层级现生效。

### D-06 WebSearch/WebFetch → **已接入** ✅

**v8 核验**：
- `headless.rs:91-92`：`tools.register("WebSearch", Arc::new(WebSearchTool::new()));` + `WebFetchTool::new()`。
- `engine.rs:135-136`：同样注册。

**评价**：真实接入。生产注册工具列表现含 13 工具（Read/Write/Edit/Glob/Grep/Bash/Task/MemoryStore/AskUser/WebSearch/WebFetch/Skill/PlanGate + Agent）。

### D-07 SkillTool → **已接入** ✅

**v8 核验**：
- `headless.rs:93`：`tools.register("Skill", Arc::new(SkillTool::new()));`
- `engine.rs:137`：同样注册。

**评价**：真实接入。

---

## 3. T 系列（todo!() 阻塞）— 全部未动 ❌

| 编号 | 位置 | v8 状态 | 阻塞功能 |
|---|---|---|---|
| **T-01** | `swarm/agent.rs:182` `BaseAgent::run` | ❌ `todo!()` 未变 | Swarm 编排完全不可用 |
| **T-02** | `swarm/commander.rs:302` `decompose_goal` | ❌ `todo!()` 未变 | 目标分解不可用 |
| **T-03** | `core/model.rs:200` `LlmPrejudge` | ❌ `todo!()` 未变 | 复杂度预判不可用 |

这三项是"诚实 stub"（符合 CLAUDE.md §1.2 规范——执行到此处 panic 而非静默返回假结果），但功能上完全空。Swarm 的 `GoalCommander.execute` 会因 `decompose_goal` panic 而无法运行。

---

## 4. 新增小缺陷

| # | 缺陷 | 严重度 | 证据 | 建议 |
|---|---|---|---|---|
| **N-01** | `AccumulatingUsageSink` dead field | 低 | `agent_loop.rs:597` 创建但 grep `usage_sink\.` 零调用；成本追踪通过 `CostBudgetGuard` 独立完成 | 移除字段或在流式 usage 处调用 `.report()` |
| **N-02** | E-04 overflow 检测用字符串匹配 | 低 | `msg.contains("context") \|\| msg.contains("too long")` 依赖 provider 错误消息文本 | 可接受（参考 pi 25+ provider 模式分类的演进方向） |
| **N-03** | `SqliteMemoryEngine` open 失败静默降级 | 低 | `Err(_) => Arc::new(InMemoryMemoryEngine::new())` 无 warn 日志 | 加 tracing::warn 提示降级 |

---

## 5. v7 → v8 修复进展汇总

```
v7 状态                         v8 状态
──────────────────────────────────────────────────────
E-01 权限 scope 硬编码    ❌  →  ✅ FIXED (infer_permission)
E-02 RiskLevel 硬编码     ❌  →  ✅ FIXED (per-tool 5 级)
E-03 Plan 模式空壳        ❌  →  ✅ FIXED (工具过滤 + 提示注入)
E-04 overflow 误判        ❌  →  ✅ FIXED (ContextOverflow 独立分流)
E-05 NullUsageSink        ❌  →  ✅ FIXED (CostBudgetGuard 独立工作)
E-06 LSP 状态误导         ❌  →  ✅ FIXED (回退 Unavailable)
──────────────────────────────────────────────────────
D-01 StdioMcpRegistry     ❌  →  ✅ WIRED
D-02 DefaultConfigEngine  ❌  →  ❌ STILL DEAD (EmptyConfig stub)
D-03 PluginLoader         ❌  →  ❌ STILL DEAD (println stub)
D-04 SqliteSessionStore   ❌  →  ❌ STILL DEAD (todo!() panic)
D-05 SqliteMemoryEngine   ❌  →  ✅ WIRED (含 fallback)
D-06 WebSearch/WebFetch   ❌  →  ✅ WIRED
D-07 SkillTool            ❌  →  ✅ WIRED
──────────────────────────────────────────────────────
T-01 BaseAgent::run       ❌  →  ❌ todo!() (未变)
T-02 decompose_goal       ❌  →  ❌ todo!() (未变)
T-03 LlmPrejudge          ❌  →  ❌ todo!() (未变)
──────────────────────────────────────────────────────
净计: 0/16                →    10/16 修复 (E 全清 + D 4/7 + T 0/3)
```

---

## 6. Commit message 准确性核查

Commit `4e3d70b` 声称 "resolve all v7 audit implementation errors (E-01~E-06) + wire dead code (D-01~D-07)"。

| 声称 | 实际 | 准确？ |
|---|---|---|
| "resolve all E-01~E-06" | E-01~E-06 全部真实修复 | ✅ 准确 |
| "wire dead code D-01~D-07" | D-01/05/06/07 接入，**D-02/03/04 未接入** | ⚠️ **不准确**（3 项遗漏） |

**结论**：E 系列声称准确，D 系列声称夸大（7 项中仅 4 项接入）。

---

## 7. 残留问题优先级（v8 更新）

### P0 — 仍会让用户遇到 panic 的项
1. **D-04 SqliteSessionStore**：`alfred sessions` / `alfred continue <id>` 会 `todo!()` panic。至少改为 `Err("not implemented")` 或接入 `SqliteSessionStore`。

### P1 — 死代码接入（"博采众长"名实差距）
2. **D-02 DefaultConfigEngine**：替换 `EmptyConfig`/`StaticConfig` → 6 层配置生效。
3. **D-03 PluginLoader**：`main.rs` 接入 `PluginLoader`/`import_claude_code`。

### P1 — todo!() 实装（核心功能阻塞）
4. **T-01/T-02 Swarm**：`BaseAgent::run` + `decompose_goal` 用 LLM 驱动。
5. **T-03 LlmPrejudge**：async `assess_complexity` 重构。

### P2 — 小缺陷清理
6. **N-01**：移除或接入 `AccumulatingUsageSink` dead field。
7. **N-03**：`SqliteMemoryEngine` 降级时加 warn 日志。

### P2 — 跨项目能力补齐（参考 `AGENT_PRODUCT_COMPARISON.md`）
8. Provider 生态（仅 Anthropic）、OS 沙箱、外部 Hooks、定时自动化、IDE bridge、会话分支树等（详见 `AGENT_PRODUCT_COMPARISON.md` 五项目对比 + `AGENT_KERNEL_COMPARISON.md` §10 跨项目深度能力矩阵）。

---

## 8. 集成度评分卡更新（v7 → v8）

| 能力域 | v7 评分 | v8 评分 | 变化原因 |
|---|---|---|---|
| AgentLoop 主循环 | 7 | **8** | E-04 overflow 修复、E-05 成本 fuse 修复 |
| 工具系统 | 5 | **7** | D-06/D-07 WebSearch/WebFetch/Skill 接入（13 工具生产注册） |
| 记忆系统 | 5 | **6** | D-05 SqliteMemoryEngine 接入（含 ProjectGroup） |
| 权限系统 | 2 | **6** | E-01 scope 精确化、E-02 risk 5 级、E-03 Plan 模式生效 |
| MCP | 1 | **4** | D-01 StdioMcpRegistry 接入（stdio 可用） |
| 配置系统 | 2 | 2 | D-02 未修复 |
| 插件系统 | 2 | 2 | D-03 未修复 |
| 会话持久化 | 2 | 2 | D-04 未修复 |
| 代码智能 | 3 | **4** | E-06 LSP 诚实回退（不再误导） |
| 子代理/Swarm | 2 | 2 | T-01/T-02 未修复 |
| 验证系统 | 8 | 8 | 无变化 |
| 多租户 | 8 | 8 | 无变化 |
| 事件溯源 | 7 | 7 | 无变化 |
| Provider 支持 | 1 | 1 | 无变化 |
| 沙箱 | 2 | 2 | 无变化 |
| Hooks/自动化 | 1 | 1 | 无变化 |

**加权总分变化**：v7 ≈ 3.5/10（已装配且正确）→ **v8 ≈ 4.5/10**。主要提升来自权限系统（2→6）、工具系统（5→7）、AgentLoop（7→8）。

**"博采众长"目标达成度**：v7 ≈ 55% → **v8 ≈ 65%**。E 系列全清消除了最严重的实现错误，4 项死代码接入让生产路径更完整。剩余瓶颈：3 项死代码（Config/Plugin/Session）+ 3 项 todo!()（Swarm/Prejudge）+ 跨项目硬能力缺口（Provider/沙箱/Hooks/IDE）。

---

*报告结束。v8 基于 HEAD `4e3d70b` 源码逐文件核验 + `cargo test --workspace`（419 passed / 0 failed / 21 ignored）+ git diff 对比 v7 基线。*
