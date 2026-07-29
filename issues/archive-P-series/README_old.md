# alfred Issues 索引

> 生成日期：2026-07-27
> 来源：代码审计 AUDIT_2026-07-27

## 审计报告

- [AUDIT_2026-07-27_simplifications_and_design_drift.md](./AUDIT_2026-07-27_simplifications_and_design_drift.md) — 完整审计报告，含问题分类、证据、修复方案总览

## Issues 列表

### P0（立即修复）

| 编号 | 标题 | 文件 |
|---|---|---|
| P-01 | alfred-perception LSP/tree-sitter 完全未实现 | [P-01_perception_tree_sitter_lsp.md](./P-01_perception_tree_sitter_lsp.md) |
| P-11 | GAP_ANALYSIS.md 报告失真 | [P-11_gap_analysis_inaccurate.md](./P-11_gap_analysis_inaccurate.md) |
| P-14 | 系统级事件溯源 + Trace + 快照 + 重放架构 | [P-14_event_sourcing_architecture.md](./P-14_event_sourcing_architecture.md) |
| P-15 | ARCHITECTURE.md 设计文档对齐修正 | [P-15_architecture_doc_alignment.md](./P-15_architecture_doc_alignment.md) |

### P1（短期修复）

| 编号 | 标题 | 文件 |
|---|---|---|
| P-02 | alfred-memory 无持久化 | [P-02_memory_persistence.md](./P-02_memory_persistence.md) |
| P-04 | alfred-sandbox 无 tree-sitter AST | [P-04_sandbox_tree_sitter.md](./P-04_sandbox_tree_sitter.md) |
| P-07 | alfred-swarm BaseAgent.run 空壳 | [P-07_swarm_base_agent_run.md](./P-07_swarm_base_agent_run.md) |
| P-13 | perception 存储分层设计（AST 缓存 + 符号/边 SQLite + 内存索引） | [P-13_perception_storage_design.md](./P-13_perception_storage_design.md) |

### P2（中期修复）

| 编号 | 标题 | 文件 |
|---|---|---|
| P-03 | alfred-server 多租户/Goal/SSE 简化 | [P-03_server_multitenant_goal_sse.md](./P-03_server_multitenant_goal_sse.md) |
| P-05 | ModelRouter 关键能力 TODO | [P-05_model_router_todo.md](./P-05_model_router_todo.md) |
| P-06 | net H2/H3 协议未实现 | [P-06_net_h2_h3.md](./P-06_net_h2_h3.md) |
| P-09 | verification LLM Judge 占位 | [P-09_verification_llm_judge_placeholder.md](./P-09_verification_llm_judge_placeholder.md) |

### P3（长期/清理）

| 编号 | 标题 | 文件 |
|---|---|---|
| P-08 | Task 工具 placeholder | [P-08_task_tool_placeholder.md](./P-08_task_tool_placeholder.md) |
| P-10 | extension watcher 泄漏 | [P-10_extension_watcher_leak.md](./P-10_extension_watcher_leak.md) |
| P-12 | MVP/Wave 注释清理 | [P-12_mvp_wave_comment_cleanup.md](./P-12_mvp_wave_comment_cleanup.md) |

## 依赖关系

```
P-11 (GAP 修正) ── 无依赖，可立即做，建立真实基线
P-12 (注释清理) ── 无依赖，可立即做；MVP_SPEC.md 已删除
P-15 (文档对齐) ── 无依赖，可立即做；ARCHITECTURE.md 各章节修正
P-14 (事件溯源)  ── 系统级基础设施，阻塞 P-13 修正

P-01 (perception tree-sitter) ── 阻塞 P-09 (NoSyntaxError 依赖 AST)
                              └─ 阻塞 P-13 (存储分层依赖 tree-sitter 提取)
P-04 (sandbox tree-sitter)     ── 与 P-01 可并行（grammar 不同）
P-13 (perception 存储)         ── 依赖 P-01 + P-14；与 P-02 (memory KG) 桥接但不阻塞
P-02 (memory 持久化)           ── 借鉴 metacodes，独立于 P-14；阻塞 P-08 (Task 工具需 TaskDAG)

P-07 (BaseAgent.run)   ── 阻塞 P-03 (Goal API 需真实 officer)
```

## 建议执行顺序

1. **阶段一（立即）**：P-11 + P-12 + P-15 — 建立真实基线，清理 MVP 残留，对齐设计文档
2. **阶段二（基础设施）**：P-14 — 事件溯源 + trace + 重放基础设施（阻塞 perception 存储修正）
3. **阶段三（短期）**：P-01 + P-04 — tree-sitter 改造（最大单项工作量，可并行）
4. **阶段四（中期）**：P-02 + P-07 + P-13 — memory 持久化（借鉴 metacodes）+ Agent 实质化 + perception 存储
5. **阶段五（长期）**：P-03, P-05, P-06, P-09 — 依赖前置完成后推进
6. **阶段六（清理）**：P-08, P-10 — 收尾