# P-15: ARCHITECTURE.md 设计文档对齐修正

> 优先级：P0
> 创建日期：2026-07-27
> 关联：P-01~P-14 全部 issue；MVP_SPEC.md 已删除
> 状态：设计文档修正案，待评审后直接改 ARCHITECTURE.md

## 背景

审计发现 ARCHITECTURE.md 与代码实现、与废弃 MVP 方案之间存在多处脱节。MVP_SPEC.md 已删除（git 历史有记录），但 ARCHITECTURE.md 内仍有引用 MVP 心智模型的段落、可观测性设计过轻、记忆/恢复设计未落地等问题。本 issue 汇总所有需要对齐的章节。

## 修正清单

### 1. 删除所有 MVP/Wave 引用

**位置**：全文搜索 `MVP` / `Wave` / `Phase 5` / `Phase 6` 等

| 位置 | 当前内容 | 修正 |
|---|---|---|
| §23 落地实施路线 | 阶段 1-15 隐含 MVP 分阶段 | 改为依赖拓扑驱动，不提"阶段"，改为"层" |
| 全文 | 无直接 MVP 字样但 §23 的阶段划分与已删 MVP_SPEC 一一对应 | §23 重写（见下） |

### 2. §4.2 依赖铁律——补齐缺失依赖

**当前**：列出 `tree-sitter`、`lsp-types` 为 `alfred-perception` 依赖，但 workspace `Cargo.toml` 无此二依赖。

**修正**：
- `alfred-perception` 依赖补加 `tree-sitter`、`tree-sitter-rust`、`tree-sitter-python`、`tree-sitter-typescript`、`lsp-types`（P-01）
- `alfred-sandbox` 依赖补加 `tree-sitter`、`tree-sitter-bash`（P-04）
- workspace `[workspace.dependencies]` 补加上述依赖
- 新增 `alfred-trace` crate（P-14）或 `alfred-infra/trace` 模块，列为 `alfred-core` 及以上依赖

### 3. §6.8 Memory——补持久化规格

**当前**：trait 定义完整，但无持久化规格。§10.1 提到"sqlite + hnswlib"但未细化。

**修正**：在 §6.8 补充：

```rust
/// 持久化记忆引擎（借鉴 metacodes sqlite + hnswlib 方案）。
/// InMemoryMemoryEngine 保留为测试/精简部署用。
pub struct SqliteMemoryEngine {
    db: rusqlite::Connection,  // WAL 模式
    // ...
}
```

并注明：
- 三通道各自 SQLite 表（auto_mem / kg_entities / kg_relations / dags / task_index）
- WAL 模式，每 turn checkpoint 落盘
- `kg_scoped_recall` 首版 SQLite FTS5，hnswlib 后续增强
- `InMemoryMemoryEngine` 为测试用，非默认

### 4. §6.9 Perception——补 tree-sitter/LSP 规格

**当前**：§14.3 提到 LSP/AST/CallGraph 但 trait 定义未约束实现方式。

**修正**：在 §6.9 补充实现约束：
- AST 必须用 tree-sitter（非正则/按行 split）
- 符号提取必须基于 tree-sitter Query（非正则）
- CallGraph 必须基于 AST function body 子树遍历（非花括号匹配）
- LSP 状态支持 `Warming`/`Ready`/`Unavailable` 三态（非只返回 `Unavailable`）
- 多语言：至少 Rust/Python/TypeScript

### 5. §13.3 命令沙箱——补 tree-sitter AST 规格

**当前**：§13.3 提到 "tree-sitter AST 分析 + dangerousPatterns + quoteContext + compoundStructure"。

**修正**：明确当前代码只有 dangerousPatterns 正则近似，tree-sitter AST 为 P-04 待实现。在 §13.3 加注释：
```
> 实现 status：dangerousPatterns 已有（正则近似），tree-sitter AST 分析待 P-04 实现。
```

### 6. §17 可观测性——补事件溯源 + 重放

**当前**：§17 只有 tracing 日志 + cassette 录制/回放。§17.4 录制/回放只覆盖 req/sse 成对录制。

**修正**：§17 新增 §17.8 事件溯源与重放（对应 P-14）：

```markdown
### 17.8 事件溯源与重放

> 对应 P-14：系统级事件 log + trace + 快照 + 重放架构。

**Event Log**（append-only，WAL）：
- 每条事件含 trace_id / span_id / parent_span_id / source(触发点) / timestamp
- 覆盖：agent_loop（ContinuePoint/fuse/tool/verification）、perception（扫描/查询/失效）、
  swarm（spawn/permission/battlefield）、memory（store/recall/upsert）、server（session/goal/sse）
- WAL 语义：业务执行前先 append 事件

**Trace 层**：span 树，按 trace_id 聚合，支持执行树可视化与瓶颈分析。

**快照层**：周期性 checkpoint 状态投影，加速恢复。

**Replay Engine**：
- 给定 trace_id 重建完整执行树
- 大规模任务跑批后交叉对比，找薄弱链路
- 链路覆盖率矩阵：哪些 span 类型被覆盖、哪些从未触发

**与 cassette 录制（§17.4）的区别**：
- cassette：req/sse 成对录制，用于不调真实 API 的回放测试
- Event Log：结构化业务事件，用于过程重放与黑盒测试
- 两者互补：cassettes 保证可重复测试，Event Log 保证可观测/可重放
```

### 7. §19 会话恢复——补 memory/perception/swarm 恢复协调

**当前**：§19.1 借鉴 metacodes suspend.json，覆盖 session conversation 恢复。但未说明 memory/perception/swarm 状态如何与 session 恢复协调。

**修正**：§19.1 补充：

```markdown
**跨 crate 恢复协调**：
- memory：SuspendInfo 落盘前 flush memory 到 SQLite；resumeRun 时从 SQLite load（见 P-02）
- perception：session 恢复时不恢复 perception 状态（perception 从项目文件重建，无 session 绑定）
- swarm：subagent session 独立持久化（PendingSubagent 场景），主 agent 恢复时恢复 subagent
```

### 8. §23 落地实施路线——重写

**当前**：阶段 1-15，隐含 MVP 分阶段，与已删 MVP_SPEC 一一对应。

**修正**：改为依赖拓扑驱动，不提"阶段"，改为"层"。并加入 P-14 事件溯源基础设施层：

```markdown
## 23. 落地实施路线

按依赖拓扑逐层实现，每层可独立编译测试。

| 层 | Crate/Issue | 核心交付 | 验收标准 |
|---|---|---|---|
| L0 | P-11 GAP 修正 + P-12 注释清理 | 真实基线 | GAP 与代码一致 |
| L1 | P-14 事件溯源基础设施 | EventLog + Span + Snapshot | append/roundtrip/重放测试 |
| L2 | `alfred-proto` | 全部共享类型 | serde roundtrip |
| L3 | `alfred-config` | ConfigEngine + schema + merge | 6层合并 + 迁移 + 热重载 |
| L4 | `alfred-core` | trait + AgentLoop + PromptRegistry + ModelRouter | mock 单轮 loop |
| L5 | P-01 `alfred-perception` | tree-sitter AST + LSP + 多语言 | 符号查询 + AST 层级 + CallGraph |
| L5 | P-04 `alfred-sandbox` | tree-sitter AST 安全分析 | 绕过测试 + dangerousPatterns |
| L5 | `alfred-permission` | deny-first + rules | 规则优先级测试 |
| L6 | P-02 `alfred-memory` | SqliteMemoryEngine（借鉴 metacodes） | 持久化 roundtrip + KG 恢复 |
| L6 | P-13 `alfred-perception` 存储 | 事件 log + 投影 + 内存索引 | 冷启动恢复 + 增量更新 |
| L6 | `alfred-verification` | 确定性检查 + VerificationAgent | gate mock + veto 测试 |
| L7 | `alfred-infra` | provider + session + net(H3) | SSE + session sqlite + H3 降级 |
| L8 | P-07 `alfred-swarm` | BaseAgent.run 实质化 + 事件 | agent 执行 + 权限桥接 |
| L8 | `alfred-tools` | 内置工具（Task 实质化 P-08） | 每工具集成测试 |
| L9 | `alfred-extensions` | 插件包 + 热加载（P-10 修泄漏） | 加载 + 热加载无泄漏 |
| L10 | P-03 `alfred-server` | HTTP/SSE + 多租户 + Goal | 越权测试 + Goal 编排 |
| L11 | `alfred-cli` | clap + TUI + headless | E2E headless |
| L12 | `alfred-sdk` | facade + builder | 嵌入示例 |
```

### 9. §2 可观测对比矩阵——补事件溯源对比

**当前**：§2.5 编排与可观测矩阵未含事件溯源/重放维度。

**修正**：§2.5 新增一行：

| 维度 | metacodes | claude-code | pi | **alfred** |
|---|---|---|---|---|
| 事件溯源/重放 | — | — | — | Event Log + Trace + Replay（P-14） |

### 10. GAP_ANALYSIS.md——已由 P-11 处理

不在此 issue 重复，P-11 专项修正。

## 实施步骤

1. 本修正案评审通过后，直接编辑 `docs/ARCHITECTURE.md` 对应章节
2. 全文搜索删除残留 `MVP`/`Wave`/`Phase N` 字样
3. §4.2 补依赖后，同步更新 workspace `Cargo.toml`（各 crate 的 Cargo.toml 由 P-01/P-04 处理）
4. §23 重写后，`docs/SWARM_DEV_PLAN.md` 归档或标注"历史规划，不再作为实现依据"（P-12 范围）

## 验收

- ARCHITECTURE.md 无 `MVP`/`Wave`/`Phase 5-15` 字样
- §4.2 依赖清单与 workspace Cargo.toml 一致
- §6.8 有 SqliteMemoryEngine 规格
- §6.9 有 tree-sitter/LSP 实现约束
- §17.8 有事件溯源与重放规格
- §19.1 有跨 crate 恢复协调
- §23 改为依赖拓扑层，含 P-01~P-14 issue 引用
- `docs/archive/` 为空（MVP_SPEC 已删）
- `docs/SWARM_DEV_PLAN.md` 归档或标注历史