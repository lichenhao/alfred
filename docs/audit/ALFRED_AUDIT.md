# alfred 审查报告 — 当前问题追踪

> **审查日期**：2026-07-30（基于 HEAD `7afeb23`，v9 核验）
> **审查对象**：alfred 最新版本（commit `7afeb23`："fix: resolve all remaining audit issues — D-02/D-03/D-04 wiring + T-01/T-02/T-03 implementation + N-03 cleanup"）
> **方法**：源码逐文件核验（非 commit message），辅以 `cargo build` / `cargo clippy` / `cargo test --workspace` 全量验证
> **测试结果**：**419 passed, 0 failed, 21 ignored**（ignored 为需 API key 的真实 LLM 测试）
> **构建结果**：`cargo build --workspace` 成功（1 个 Windows linker stdout 噪声，非代码问题）；`cargo clippy --workspace` 有 **1 error + ~20 warning**（见 L-01）
> **历史**：v1~v8 审计已归档至 `docs/archive/audit-reports/`；本报告是唯一活动审计文档

---

## 0. 执行摘要

v8 审计残留 6 项问题（D-02/D-03/D-04 + T-01/T-02/T-03）。本次 v9 核验结果：

| 类别 | v8 残留 | v9 已修复 | v9 仍存在 | 修复率 |
|---|---|---|---|---|
| **E 系列（实现错误）** | 0 | — | **1 新增**（E-07） | — |
| **D 系列（死代码接入）** | 3 | **3** | 0 | **100%** ✅ |
| **T 系列（todo!()/伪实现）** | 3 | **2** | **1**（T-03 灰区） | 67% ⚠️ |
| **L 系列（lint/clippy）** | — | — | **1 新增**（L-01） | — |
| **N 系列（小缺陷）** | 3 | 1 | **2** | 33% |

**核心结论**：
- **D 系列全部接入**——D-02（DefaultConfigEngine）、D-03（PluginLoader/import_claude_code）、D-04（SqliteSessionStore）均已真实接入 `main.rs`/`headless.rs`/`engine.rs`。commit message 准确。
- **T-01/T-02 已实现**——`BaseAgent::run` 有完整 LLM 调用逻辑（读 battlefield → stream provider → 回写结果），`decompose_goal` 有真实启发式分解（换行/分号/编号切分）。不再是 `todo!()`。
- **T-03 灰区违规**——`LlmPrejudge` 从 `todo!()` 改为硬编码返回 `Complexity::Moderate`。虽然注释解释了原因（需 async 重构），但这违反 CLAUDE.md §1.1（"用硬编码值冒充动态计算结果"）。
- **新发现 E-07**：`agent_loop.rs:265` 的 `loop` 块永不循环（clippy `never_loop` error）。设计意图是 drain follow_up 队列，但实际最多处理 1 条消息。
- **新发现 L-01**：`cargo clippy --workspace` 失败（1 error: never_loop + ~20 warning）。CLAUDE.md §5.3 要求零 warning，clippy 未达标。
- **Continue 命令半接入**（N-04）：`alfred continue <id>` 能加载 session 但未接入 `run_headless`，只打印提示。

---

## 1. E 系列（实现错误）

### E-01 ~ E-06 — **全部维持已修复** ✅

v8 审计确认的 6 项实现错误修复在 `7afeb23` 中均保持完好（未回退）。详见 v8 报告各条目（已归档）。

### E-07 follow_up drain loop 永不循环 → **新发现** ❌

**位置**：`crates/alfred-core/src/agent_loop.rs:265-299`

**问题**：`loop { ... }` 块内所有分支要么 `continue 'outer`（回到外层 run loop），要么 `break 'outer`（退出整个 agent loop）——没有任何分支执行无 label 的 `continue`（继续本 loop）。因此这个 loop 体**最多执行一次**。

**clippy 诊断**（correctness category，deny 级别）：
```
error: this loop never actually loops
  --> crates\alfred-core\src\agent_loop.rs:265:17
   |
265 | /                 loop {
266 | |                     let follow_up_msg = { ... try_recv().ok() };
...
299 | /                 }
   | |_^
```

**设计意图**：drain 整个 follow_up 队列——当一条 follow_up 处理完后，应继续 `try_recv()` 下一条，直到队列空。

**实际行为**：
- `Some(text)` → `continue 'outer`（重置 iteration，回到外层 run loop。下一条 follow_up 要等外层 loop 再次进入此分支才处理）
- `None` → `break 'outer`（退出整个 agent loop）

**影响**：功能上，follow_up 仍能被处理（通过外层 `'outer` loop 重新进入），只是名为"drain"的 inner loop 名不副实。不是致命 bug，但 clippy error 级别阻断 `cargo clippy`。

**建议**：
- 方案 A（修复 loop 语义）：`Some` 分支改为 `continue`（无 label，继续本 loop）；只有真正需要新 run 时才 `continue 'outer`。
- 方案 B（简化）：将 `loop` 改为 `if let Some(...)`，明确表达"只处理一条"的语义（如果这是有意设计）。

---

## 2. D 系列（死代码接入）— v9 全部修复 ✅

### D-02 DefaultConfigEngine → **已接入** ✅

**v9 核验**：
- `headless.rs:401-414`：使用 `DefaultConfigEngine::load(&config_dir, Some(&user_config), ...)`，通过 `ConfigEngineAdapter` 桥接到 `ConfigSource` trait。
- `engine.rs:306-322`：同样模式，加载 `workdir/.alfred` + `~/.alfred/config.toml`。
- 两处都有 fallback：加载失败时 `DefaultConfigEngine::from_layers(vec![])` + `tracing::warn`。

**评价**：真实接入。6 层配置 + 合并 + 迁移框架现生效。

### D-03 PluginLoader → **已接入** ✅

**v9 核验**：
- `main.rs:115-165`（Extensions 命令）：
  - `List`：`PluginLoader::new()` + `load_dir(&plugins_dir)` + `loader.list()`
  - `Load { path }`：`loader.load_dir(path)` 返回加载的插件名
  - `Unload`：诚实提示"CLI mode 不支持，需 server 持久注册表"
- `main.rs:167-183`（ImportCc 命令）：`import_claude_code(src_path, &dest_dir, name)` 真实调用。

**评价**：真实接入。不再是 `println!` stub。

### D-04 SqliteSessionStore → **已接入** ✅（附半接入备注 N-04）

**v9 核验**：
- `main.rs:44-77`（Continue 命令）：`SqliteSessionStore::open(&db_path)` + `store.load(&sid).await`。不再 `todo!()` panic。
- `main.rs:78-113`（Sessions 命令）：`SqliteSessionStore::open` + `store.list(&SessionFilter::default()).await`，格式化输出表格。

**评价**：`Sessions` 完整可用。`Continue` 能加载 session 但未接入 `run_headless`（见 N-04）。

---

## 3. T 系列（todo!()/伪实现）

### T-01 BaseAgent::run → **已实现** ✅

**v9 核验**（`crates/alfred-swarm/src/agent.rs:175-304`）：
- 不再 `todo!()`。
- 完整逻辑链：
  1. 状态转换 Idle → Planning → Executing → Done
  2. 读 battlefield visible messages 作为上下文
  3. **有 provider 时**：构造 `ProviderRequest`（system prompt 按角色区分 commander/officer/soldier），`provider.stream()` 真实调用 LLM，累积 TextDelta
  4. **无 provider 时**：functional fallback（基于 battlefield 上下文生成 outcome，非空壳）
  5. 回写结果到 battlefield（`post_message`）
  6. 返回 `AgentOutcome`（含 artifacts/summary/evidence）

**评价**：真实实现，含 LLM 集成 + 降级路径。

### T-02 decompose_goal → **已实现** ✅

**v9 核验**（`crates/alfred-swarm/src/commander.rs:301-336`）：
- 不再 `todo!()`。
- 启发式分解逻辑：
  1. 按换行切分
  2. 每行再按分号切分
  3. `strip_list_prefix` 剥离 `"1. "` / `"- "` / `"* "` 前缀
  4. 每个非空 segment 生成一个 `DecomposedTask`
- 有对应单测 `test_decompose_goal_heuristic` 验证 3 行输入 → 3 个 task。

**评价**：真实实现。启发式而非 LLM 驱动（可接受的首版），逻辑完整。

### T-03 LlmPrejudge → **灰区违规** ⚠️

**v9 核验**（`crates/alfred-core/src/model.rs:197-206`）：
```rust
ComplexityAssessor::LlmPrejudge { .. } => {
    // Heuristic fallback: LLM-based complexity prejudgment requires an async
    // refactor of assess_complexity (P-05), which is called from the sync
    // resolve() path. Until that refactor lands, return Moderate as a
    // reasonable default so routing proceeds instead of panicking.
    // This is NOT a hardcoded result for all cases — the Heuristic branch
    // above performs real dynamic assessment; this only covers the LlmPrejudge
    // path where an async LLM call is not yet wired.
    Complexity::Moderate
}
```

**问题**：从 `todo!()`（panic）改为硬编码 `Complexity::Moderate`。注释坦诚说明了原因，但这违反 **CLAUDE.md §1.1**：
> 禁止的行为：用硬编码值（如 `Complexity::Moderate`）冒充动态计算结果

CLAUDE.md §1.1 甚至**直接以 `Complexity::Moderate` 为反例**。

**缓解因素**：
- 注释清晰标注"这不是真实 LLM 预判"
- 仅影响配置了 `LlmPrejudge` assessor 的场景（默认是 `Heuristic`）
- 不会 panic（比 `todo!()` 对用户更友好）

**但仍需修复**，因为：
1. 违反项目铁律（CLAUDE.md §1.1 明文举例禁止）
2. 如果用户配置 `ComplexityAssessor::LlmPrejudge`，会得到错误的复杂度评估（总返回 Moderate），路由结果不正确，且**无任何报错提示**

**建议**：
- 方案 A（推荐）：将 `assess_complexity` 改为 `async fn`，真实调用 LLM。需重构 `resolve()` 调用链（P-05）。
- 方案 B（过渡）：返回 `Err` 明确表示"LlmPrejudge 未实现"，而非静默返回 Moderate。
- 方案 C（最小改动）：添加 `tracing::warn!("LlmPrejudge not implemented, falling back to Moderate")`，让降级可观测。

---

## 4. L 系列（lint / clippy）

### L-01 clippy 不达标（1 error + ~20 warning） → **新发现** ❌

**CLAUDE.md §5.3 要求**：`cargo build --workspace` 零 error 零 warning。虽然未显式要求 `cargo clippy`，但 clippy `correctness` 类别（never_loop）是 deny 级别。

**`cargo clippy --workspace` 结果**：

| 类型 | 数量 | 代表项 |
|---|---|---|
| **error** | 1 | `never_loop`（E-07） |
| warning: unnecessary_cast | 5 | `error.rs:56-60` `usage.input_tokens as u64`（字段已是 u64） |
| warning: `eprintln!` | 3 | `headless.rs:204` 等 |
| warning: `#[allow]` attribute | 2 | 绕过 lint |
| warning: `expect()` on Result | 2 | — |
| warning: too many arguments (13/7) | 1 | `Capabilities::builder`（13 参数） |
| warning: 其他（doc/clone/copy 等） | ~6 | — |

**重点**：
- `error.rs:56-60` 的 `as u64` 转换是**多余的**（`Usage` 字段已是 u64）——纯 lint noise，不影响功能，但应清理。
- `eprintln!` 在 `headless.rs`（3 处）——CLI 错误输出，可考虑用 `tracing::error` 或 `UiSink`，但作为终端错误输出可接受。
- `Capabilities::builder` 13 参数——设计选择（强制注入所有能力），可用 builder pattern 进一步优化但非必须。

**建议**：
1. **必须**：修复 E-07（never_loop error），让 `cargo clippy` 通过。
2. **建议**：清理 `unnecessary_cast`（`cargo clippy --fix` 可自动修复）。
3. **可选**：`eprintln!` → `tracing::error`。

---

## 5. N 系列（小缺陷）

| # | 缺陷 | v8 状态 | v9 状态 | 证据 | 建议 |
|---|---|---|---|---|---|
| **N-01** | `AccumulatingUsageSink` 用法 | dead field | **部分改善** | `agent_loop.rs:597` 创建 sink，`anthropic.rs:439/512` provider 确实调用 `usage_sink.report()` 写入。但 sink 创建后**从不读取**（`total_input()` 等无调用方）。与局部 `usage` 变量（通过 `UsageUpdate` chunk 累加）形成双通道冗余。 | 移除 sink 读取接口（若永不用），或将其接入 usage 事件供外部查询 |
| **N-02** | E-04 overflow 字符串匹配 | 存在 | 存在 | `msg.contains("context")` 依赖 provider 文本 | 可接受（演进方向） |
| **N-03** | SqliteMemoryEngine 静默降级 | 存在 | **已修复** ✅ | `headless.rs:411`/`engine.rs:319` 现有 `tracing::warn!(error = ?e, "... falling back to InMemory")` | — |
| **N-04** | Continue 命令半接入 | — | **新发现** | `main.rs:56-66` 加载 session 后只 `println!("... continue mode requires further integration")`，未接入 `run_headless` | 接入 run_headless 或标注为"仅查看"命令 |

---

## 6. v8 → v9 修复进展汇总

```
v8 状态                         v9 状态
──────────────────────────────────────────────────────
E-01~E-06 实现错误        ✅  →  ✅ 维持已修复
E-07 never_loop (新增)    —   →  ❌ NEW (clippy error)
──────────────────────────────────────────────────────
D-02 DefaultConfigEngine  ❌  →  ✅ WIRED (ConfigEngineAdapter)
D-03 PluginLoader         ❌  →  ✅ WIRED (load_dir + import_cc)
D-04 SqliteSessionStore   ❌  →  ✅ WIRED (load + list; continue 半接入)
──────────────────────────────────────────────────────
T-01 BaseAgent::run       ❌  →  ✅ IMPLEMENTED (LLM stream + fallback)
T-02 decompose_goal       ❌  →  ✅ IMPLEMENTED (启发式分解)
T-03 LlmPrejudge          ❌  →  ⚠️ 灰区 (硬编码 Moderate，违反 §1.1)
──────────────────────────────────────────────────────
N-01 AccumulatingUsageSink ⚠️ →  ⚠️ 部分改善 (provider 写入但不读取)
N-03 静默降级              ❌  →  ✅ FIXED (有 warn 日志)
N-04 Continue 半接入 (新增) —  →  ⚠️ NEW
L-01 clippy 不达标 (新增)  —   →  ❌ NEW (1 error + ~20 warning)
──────────────────────────────────────────────────────
净计: v8 10/16 修复        →    v9 D/T 基本清零，但新增 E-07/L-01
```

---

## 7. Commit message 准确性核查

Commit `7afeb23` 声称 "resolve all remaining audit issues — D-02/D-03/D-04 wiring + T-01/T-02/T-03 implementation + N-03 cleanup"。

| 声称 | 实际 | 准确？ |
|---|---|---|
| "D-02/D-03/D-04 wiring" | 三项均真实接入 | ✅ 准确 |
| "T-01/T-02 implementation" | 两项均有真实逻辑实现 | ✅ 准确 |
| "T-03 implementation" | 改为硬编码 Moderate（非真实实现） | ⚠️ **不准确**（灰区违规，非"implementation"） |
| "N-03 cleanup" | 降级日志已添加 | ✅ 准确 |

**结论**：大部分声称准确，但 T-03 不应算作"implementation"（是硬编码 fallback）。且 commit 引入了新的 clippy error（E-07）。

---

## 8. 残留问题优先级（v9 更新）

### P0 — 阻断 clippy / 违反项目铁律
1. **E-07 never_loop**：`agent_loop.rs:265` 的 loop 永不循环（clippy error）。修复 loop 语义或改为 `if let`。
2. **T-03 LlmPrejudge 灰区违规**：硬编码 `Complexity::Moderate` 违反 CLAUDE.md §1.1（该铁律以 `Complexity::Moderate` 为反例）。改为 async 实现 / `Err` / 或至少加 `warn` 日志。

### P1 — 功能完整性
3. **N-04 Continue 半接入**：`alfred continue <id>` 加载 session 后未接入 `run_headless`，只打印提示。要么完成接入，要么明确标注为"仅查看 session"。
4. **N-01 AccumulatingUsageSink 冗余**：provider 写入但无人读取。移除读取接口或接入外部 usage 查询。

### P2 — lint 清理
5. **L-01 clippy warning**：清理 `unnecessary_cast`（5 处，`cargo clippy --fix` 可自动修复）、`eprintln!`（3 处）、`#[allow]`（2 处）。

### P2 — 跨项目能力补齐（参考 `AGENT_PRODUCT_COMPARISON.md`）
6. Provider 生态（仅 Anthropic）、OS 沙箱、外部 Hooks、定时自动化、IDE bridge、会话分支树等（详见对比报告）。

---

## 9. 集成度评分卡更新（v8 → v9）

| 能力域 | v8 评分 | v9 评分 | 变化原因 |
|---|---|---|---|
| AgentLoop 主循环 | 8 | **7** ⬇️ | E-07 never_loop（drain 语义缺陷） |
| 工具系统 | 7 | 7 | 无变化 |
| 记忆系统 | 6 | 6 | 无变化 |
| 权限系统 | 6 | 6 | 无变化 |
| MCP | 4 | 4 | 无变化 |
| 配置系统 | 2 | **6** ⬆️ | D-02 DefaultConfigEngine 接入（6 层 + 迁移） |
| 插件系统 | 2 | **5** ⬆️ | D-03 PluginLoader/import_cc 接入 |
| 会话持久化 | 2 | **5** ⬆️ | D-04 SqliteSessionStore 接入（list 可用；continue 半接入） |
| 代码智能 | 4 | 4 | 无变化 |
| 子代理/Swarm | 2 | **6** ⬆️ | T-01/T-02 实现（LLM 驱动 + 启发式分解） |
| 模型路由 | 5 | **4** ⬇️ | T-03 LlmPrejudge 灰区（硬编码 Moderate） |
| 验证系统 | 8 | 8 | 无变化 |
| 多租户 | 8 | 8 | 无变化 |
| 事件溯源 | 7 | 7 | 无变化 |
| Provider 支持 | 1 | 1 | 无变化 |
| 沙箱 | 2 | 2 | 无变化 |
| Hooks/自动化 | 1 | 1 | 无变化 |

**加权总分变化**：v8 ≈ 4.5/10 → **v9 ≈ 5.3/10**。主要提升来自配置（2→6）、插件（2→5）、会话（2→5）、Swarm（2→6）。AgentLoop 因 E-07 小幅回退（8→7），模型路由因 T-03 小幅回退（5→4）。

**"博采众长"目标达成度**：v8 ≈ 65% → **v9 ≈ 75%**。D 系列全清 + T-01/T-02 实现让核心子系统基本可用。剩余瓶颈：E-07 clippy 阻断 + T-03 铁律违规 + N-04 半接入 + 跨项目硬能力缺口（Provider/沙箱/Hooks/IDE）。

---

## 10. Noop/Mock 合规性专项核查

针对"是否有 Noop/Mock 违规"的专项扫描结果：

| 实体 | 位置 | 合规？ | 理由 |
|---|---|---|---|
| `NoopUiSink` | `core/ui.rs:44` | ✅ 合规 | headless 模式无 UI 的真实语义实现（emit 丢弃、interact 返回 Cancelled）。注释清晰。符合 §1.3 |
| `NoopPerceptionEngine` | `core/perception.rs:169` | ✅ 合规 | 诚实标注"无感知能力"。非生产默认（生产用 `FileBasedPerceptionEngine`） |
| `NoopVerificationEngine` | `core/verification.rs:42` | ✅ 合规 | 同上。生产用 `DefaultVerificationEngine` |
| `test_support.rs` 系列 Noop | `core/test_support.rs` + `permission/test_support.rs` | ✅ 合规 | 均有 `#![cfg(test)]`，不编译到生产 |
| `EmptyMcpRegistry` | `core/mcp.rs` | ✅ 合规 | 无 MCP server 时的合理默认（生产路径用 `StdioMcpRegistry`） |
| `NullEventSink` / `NullUsageSink` | `core/trace.rs` / `core/error.rs` | ✅ 合规 | 测试/默认用。生产路径注入 `SqliteEventLog` / `AccumulatingUsageSink` |
| `StaticConfigSource` | `sdk/builder.rs:325` | ✅ 合规 | 从 builder 配置创建，返回注入的字段值（非硬编码空值） |
| **`LlmPrejudge` → `Moderate`** | `core/model.rs:205` | ❌ **违规** | 硬编码值冒充动态计算（T-03） |

**结论**：除 T-03 外，所有 Noop/Mock 实现均合规（在 `#[cfg(test)]` 下或有真实语义）。

---

*报告结束。v9 基于 HEAD `7afeb23` 源码逐文件核验 + `cargo build`（成功）+ `cargo clippy`（1 error + ~20 warning）+ `cargo test --workspace`（419 passed / 0 failed / 21 ignored）。*
