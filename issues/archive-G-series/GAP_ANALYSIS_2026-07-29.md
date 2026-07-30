# alfred Gap Analysis Issues (G-Series)

> 创建日期：2026-07-29
> 来源：源码深度分析 + 参考产品（claude-code/metacodes/pi）对照
> 范围：已有 P-01~P-15 未覆盖的实现短板、假实现、设计缺陷

## 概述

通过逐文件源码分析 15 个 crate（150 个 Rust 文件），对照 claude-code、metacodes、pi 三个 agent 产品的实现经验，找出当前 alfred 项目的实现短板。本系列 issue 聚焦已有 P-01~P-15 未覆盖的 gap，特别是假实现、空代码、noop/mock 类严重错误。

## 严重违规汇总

### 假实现 / 空代码 / Noop（违反 CLAUDE.md §1.1 铁律）

| Issue | 标题 | 严重程度 |
|-------|------|---------|
| G-01 | 7 个 Noop 结构体违规进入生产代码 | 🔴 P0 |
| G-02 | CLI/Server 会话空壳 (HeadlessSess/ProdSess/AllowAllPerm/NoopSandbox) | 🔴 P0 |
| G-04 | WebSearch/WebFetch/AskUser/PlanGate 四个工具假实现 | 🟡 P1 |
| G-05 | MCP 仅 trait 定义无客户端实现 | 🟡 P1 |
| G-14 | 知识图谱与记忆系统未接入 AgentLoop（有实现但不用） | 🟡 P1 |

### 事件规范违规（违反 CLAUDE.md §4.1/§4.2）

| Issue | 标题 | 严重程度 |
|-------|------|---------|
| G-03 | SSE 事件流不符合 EventEnvelope 规范 + 缺少 7 个生命周期事件 | 🔴 P0 |
| G-17 | 黑盒测试覆盖严重不足 | 🔴 P0 |

### Loop Harness / 工作时序缺陷

| Issue | 标题 | 严重程度 |
|-------|------|---------|
| G-07 | Loop Harness 缺少双熔断器 (ZeroGain + SameToolError) | 🟡 P1 |
| G-08 | 工具系统缺少并发安全判定 + 流式执行 | 🟡 P1 |
| G-09 | Injection 通道一次性消费 — continue/steer 二次注入 panic | 🟡 P1 |
| G-11 | 上下文管理缺少 boundary cache + 5 级 compact 策略 | 🟡 P1 |
| G-16 | 错误恢复缺少 fallback model + streaming 降级 | 🟠 P2 |

### Swarm 协同 / 知识图谱缺陷

| Issue | 标题 | 严重程度 |
|-------|------|---------|
| G-06 | Swarm 协同作战能力缺失 — 群战变混战 | 🟡 P1 |
| G-19 | 知识图谱化协同关系缺失 — Agent 协同无结构化建模 | 🟠 P2 |

### 模型 / 感知 / Skill / UI / 安全缺陷

| Issue | 标题 | 严重程度 |
|-------|------|---------|
| G-10 | 缺少 Skill 执行引擎 | 🟠 P2 |
| G-12 | 模型路由器 LlmPrejudge 硬编码 + 缺少 thinking level 映射 | 🟠 P2 |
| G-13 | 感知系统仅支持 Rust + diagnostics 空实现 + 无 LSP 集成 | 🟡 P1 |
| G-15 | 多 session 并发 + 租户隔离实现不完整 | 🟡 P1 |
| G-18 | UI 交互事件类型错误 + Permission dialog 未实现 | 🟠 P2 |

## 与已有 P-Series 的关系

| G-Issue | 关联 P-Issue | 关系 |
|---------|-------------|------|
| G-01 | — | 新发现：7 个 Noop 结构体的完整清单和证据 |
| G-02 | — | 新发现：CLI/Server 空壳的完整证据链 |
| G-03 | P-03, P-14 | 补充：P-03 提到 SSE 简化，G-03 详细列出 EventEnvelope 和 7 个缺失事件 |
| G-04 | P-08 | 补充：P-08 仅覆盖 Task 工具，G-04 覆盖另外 4 个假实现工具 |
| G-05 | — | 新发现：MCP 无客户端实现 |
| G-06 | P-07 | 补充：P-07 仅覆盖 BaseAgent.run 空壳，G-06 覆盖 decompose_goal/DAG/验收/资源锁 |
| G-07 | — | 新发现：缺少 ZeroGain/SameToolError 双熔断 |
| G-08 | — | 新发现：缺少工具并发安全判定 |
| G-09 | — | 新发现：injection 一次性消费导致 panic |
| G-10 | — | 新发现：Skill 仅文件加载无执行引擎 |
| G-11 | — | 新发现：缺少 boundary cache + 5 级 compact |
| G-12 | P-05 | 补充：P-05 提到 ModelRouter TODO，G-12 详细列出 thinking level 缺失 |
| G-13 | P-01, P-13 | 补充：P-01 覆盖 tree-sitter/LSP，G-13 补充 diagnostics 空实现和多语言 |
| G-14 | P-02 | 补充：P-02 提到 memory 持久化，G-14 指出实现已存在但未接入 AgentLoop |
| G-15 | P-03 | 补充：P-03 提到多租户简化，G-15 详细列出 tenant_id 不一致和无 session 限制 |
| G-16 | — | 新发现：缺少 fallback model + streaming 降级 |
| G-17 | — | 新发现：黑盒测试覆盖 7 个必须项全部缺失 |
| G-18 | — | 新发现：UI 事件类型错误 + Permission dialog 缺失 |
| G-19 | — | 新发现：Agent 协同关系未知识图谱化 |

## 优先级排序

### 立即修复（P0）
1. **G-01** — 删除 7 个 Noop 结构体，改 builder 模式
2. **G-02** — CLI/Server 接入已有真实实现（infra/permission/sandbox）
3. **G-03** — 补全 EventEnvelope + 7 个生命周期事件
4. **G-17** — 黑盒测试覆盖 7 个必须项

### 短期修复（P1）
5. **G-04** — 4 个假实现工具改为真实实现或返回 Err
6. **G-05** — MCP 客户端实现
7. **G-06** — Swarm 协同：decompose_goal 接 LLM + DAG + 验收修复
8. **G-07** — 双熔断器 ZeroGain + SameToolError
9. **G-08** — 工具并发安全判定 + 流式执行
10. **G-09** — Injection 通道可重复使用
11. **G-11** — Boundary cache + 5 级 compact
12. **G-13** — 感知多语言 + diagnostics 修复
13. **G-14** — AgentLoop 接入已有 memory/KG 实现
14. **G-15** — 多租户隔离修复

### 中期修复（P2）
15. **G-10** — Skill 执行引擎
16. **G-12** — Thinking level 映射 + LlmPrejudge 接 LLM
17. **G-16** — Fallback model + streaming 降级
18. **G-18** — UI 事件类型 + Permission dialog
19. **G-19** — Agent 协同关系知识图谱化

## 依赖关系

```
G-01 (Noop 删除) ─────── 阻塞 G-14（memory 接入前需删除 NoopMemoryEngine）
G-02 (CLI/Server 空壳) ── 阻塞所有黑盒测试（G-17）
G-03 (事件规范) ──────── 阻塞 G-17（黑盒测试依赖事件格式）
G-05 (MCP) ──────────── 独立可并行
G-06 (Swarm) ────────── 依赖 G-14（KG 接入）和 G-19（协同 KG）
G-07 (双熔断) ────────── 独立可并行
G-08 (工具并发) ──────── 独立可并行
G-09 (Injection) ─────── 独立可并行
G-11 (Compact) ──────── 独立可并行
G-14 (Memory 接入) ───── 依赖 G-01
G-17 (黑盒测试) ──────── 依赖 G-02 + G-03
G-19 (协同 KG) ──────── 依赖 G-06 + G-14
```