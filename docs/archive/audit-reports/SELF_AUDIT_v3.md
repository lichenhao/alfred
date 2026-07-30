# 自审报告 v3 — 跨产品深度对比后修复计划

> 日期：2026-07-29
> 基于：`docs/audit/AGENT_KERNEL_COMPARISON.md` v2 + 源码逐项核验

---

## 1. 审计范围

基于跨产品深度对比报告（alfred vs metacodes vs claude-code vs forgecode vs pi），对 v2 修复后的残留问题进行源码级逐项核验，并纳入用户修正的设计方向：

- **跨项目知识共享**（非跨租户）：同一人的多个 Rust 项目应共享编码习惯/风格，迎合项目组要求
- **Swarm 依赖 subagent + KG**：主 agent 根据项目复杂度决策装配（调研脑暴 vs 协同作战）
- **博取重长**：吸收优秀项目智慧，剔除过度设计/冗余/重复

---

## 2. 逐项核验结果

### 2.1 确认仍存在的问题

| 编号 | 问题 | 证据 | 严重度 | CLAUDE.md 违规 |
|---|---|---|---|---|
| G-06 | `BaseAgent::run` 用 `fs.write` 非 LLM | `agent.rs:213` | 高 | §1.1 伪实现 |
| G-08a | safe 工具路径无 `ToolCallStart` emit | `agent_loop.rs:838-880` | 中 | — |
| G-10 | `SkillTool` 仅返回文本 | `exec.rs:556-559` | 低 | — (诚实返回) |
| G-12 | `LlmPrejudge` 硬编码 `Moderate` | `model.rs:197-200` | 中 | §1.1 硬编码 |
| G-16 | `EngineHandle::new_mock()` 生产代码 | `engine.rs:318-448` | 高 | §1.1 Mock 填充 |
| G-17 | `headless.rs:403 run_server` 死代码 | `headless.rs:403` | 低 | §6.1 死代码 |
| G-18 | `MemoryEngine::distill` trait 默认返回空 vec | `memory.rs:49-57` | 中 | §1.3 trait 默认空 |
| G-19 | `AlfredBuilder` 填 Noop perception/verification | `builder.rs:264-265` | 中 | §1.1 Noop 填充 |
| G-20 | `UiSink::interact` 推 `MessageDelta` 而非 `UiPending` | `ui_sink.rs:106-108` | 中 | — (语义错误) |
| G-21 | CLI/server 仍用 `NoopPerceptionEngine` | `headless.rs:393`, `engine.rs:298` | 高 | §1.1 Noop 填充 |
| G-22 | CLI/server 仍用 `NoopVerificationEngine` | `headless.rs:394`, `engine.rs:299` | 高 | §1.1 Noop 填充 |
| G-23 | `decompose_goal` 用字符串分割 | `commander.rs:300-318` | 中 | §1.1 伪实现 |
| G-24 | `AgentTool` 未在 CLI/server 注册 | `headless.rs:88`, `engine.rs:132` | 中 | — |

### 2.2 用户修正的设计方向

| 原报告 | 用户修正 | 影响 |
|---|---|---|
| "跨租户知识共享" | **跨项目知识共享**：同一人多项目共享编码习惯/风格 | Memory scope 增加 `project_group` 层级 |
| "Swarm 3 层军团" | **Swarm 依赖 subagent+KG**：主 agent 根据复杂度决策装配 | Swarm 重构为 subagent+KG 驱动 |

### 2.3 已修复确认（v2 成果）

G-01/02/03/04(partial)/05(partial)/09/13/14(partial)/15 — 均已确认修复。

---

## 3. 修复计划

### Phase 1: 消除伪实现（CLAUDE.md 合规）

| 编号 | 修复 | 文件 |
|---|---|---|
| G-18 | `distill` trait 默认 → 移除默认实现，改为必需方法 | `alfred-core/src/memory.rs` |
| G-12 | `LlmPrejudge` → `todo!()` 替代硬编码 | `alfred-core/src/model.rs` |
| G-20 | `UiSink::interact` 推 `UiPending` 而非 `MessageDelta` | `alfred-server/src/ui_sink.rs` |
| G-16 | 删除 `EngineHandle::new_mock()` | `alfred-server/src/engine.rs` |
| G-17 | 删除 `headless.rs::run_server` 死代码 | `alfred-cli/src/headless.rs` |

### Phase 2: 接入真实引擎

| 编号 | 修复 | 文件 |
|---|---|---|
| G-21 | CLI/server 接入 `FileBasedPerceptionEngine` | `headless.rs`, `engine.rs`, `Cargo.toml` |
| G-22 | CLI/server 接入 `DefaultVerificationEngine` | 同上 |
| G-19 | `AlfredBuilder` 移除 Noop 默认，改为必需注入 | `builder.rs` |
| G-24 | CLI/server 注册 `AgentTool::new_with_deps` | `headless.rs`, `engine.rs` |

### Phase 3: Swarm 重构

| 编号 | 修复 | 文件 |
|---|---|---|
| G-06 | `BaseAgent::run` → `todo!()` 标记延后 | `agent.rs` |
| G-23 | `decompose_goal` → `todo!()` 标记延后 | `commander.rs` |

### Phase 4: 跨项目知识共享设计

Memory scope 增加 `project_group` 层级，同人多项目共享编码习惯。

### Phase 5: 收敛测试验证

通过 server SSE 全流程验证修复正确性。

---

## 4. 实施记录

（实施过程中填写）
