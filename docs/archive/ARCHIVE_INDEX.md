# 文档归档索引

> **归档日期**：2026-07-30（v9 更新）
> **目的**：清理过时文档，保留最新最正确的设计与审计文档。归档文件仅作历史追溯用，不作为当前事实来源。
> **当前事实来源**：见本目录树的"活动文档"清单。

---

## 活动文档（当前有效，不要删除）

### 设计规格
- `docs/ARCHITECTURE.md` — 最终架构设计（评审版），24 章，alfred 的权威设计文档
- `docs/TECHNICAL_DESIGN.md` — 技术落地方案（crate Cargo.toml + 数据结构 + 时序图 + 测试策略）
- `CLAUDE.md` — 项目强制规约（禁止伪实现、黑盒测试铁律、事件规范、编译约束、代码风格）

### 审计与对比（当前事实来源）
- `docs/audit/ALFRED_AUDIT.md` — **最新审查报告**（唯一权威问题追踪，基于 HEAD `7afeb23`；v9：D 全清 + T-01/02 实现 + T-03/L-01/E-07 残留）。CLAUDE.md §1.5 引用此文档。
- `docs/audit/AGENT_PRODUCT_COMPARISON.md` — 五项目设计对比（metacodes/forgecode/pi/claude-code，13 大类 80+ 子项）
- `docs/audit/AGENT_KERNEL_COMPARISON.md` — v6 内核对比 + 谎言检测 + §10 跨项目深度能力嗅探（30+ 项）。历史溯源参考。
- `docs/audit/README.md` — audit 目录索引 + 问题编号体系说明

### 参考资料索引
- `docs/reference-extract/README.md` — 三参考项目（metacodes/claude-code/pi）经验提取索引
- `docs/reference-extract/{metacodes,claude-code,pi}-extract.md` — 提取的精确代码/数据结构/阈值

### 运行配置
- `presets/` — 默认模型目录、配置模板、系统提示段
- `tests/README.md` — 测试套件说明

---

## 归档文档（过时，仅作历史追溯）

### `docs/archive/audit-reports/` — 历史审计报告（已被当前 ALFRED_AUDIT.md 取代）

| 文件 | 日期 | 归档原因 |
|---|---|---|
| `AUDIT_REVIEW_2026-07-27.md` | 2026-07-27 | P-01~P-12 确认，已被 archive-P-series 取代 |
| `AUDIT_REVIEW_v2.md` | 2026-07-27 | P-01~P-15 确认，已被 archive-P-series 取代 |
| `GAP_ANALYSIS.md` | 2026-07-27 | 自相矛盾（P-11 指出 52✅/0⚠️/0❌ 不实），误导性强 |
| `CROSS_ANALYSIS_REPORT.md` | 2026-07-29 | 描述的 Noop 违规（G-01）已修复；CLAUDE.md §1.5 已更新引用 |
| `SELF_AUDIT_2026-07-29.md` | 2026-07-29 | 测试数 343 已过期；G 系列状态已被 v7 重新核验 |
| `SELF_AUDIT_v3.md` | 2026-07-29 | 大部分 issue（G-16~G-22）已修复；残留项已被 v7 取代 |
| `ALFRED_INTEGRATED_AUDIT_v7.md` | 2026-07-30 | v7 综合审查（E/D/T 清单），已被 `ALFRED_AUDIT.md`（v8 核验）取代 |

### `docs/archive/dev-plans/` — 历史开发计划（已完成或过时）

| 文件 | 日期 | 归档原因 |
|---|---|---|
| `CRATE_CLARIFICATION_AND_EVAL_GAPS.md` | 2026-07-28 | crate 结构已稳定；评测 gap 已在 v7 §3.4 覆盖 |
| `SWARM_DEV_PLAN.md` | 2026-07-26 | 初始 15 crate 并行编码波次计划，已完成（Wave 0-7 全部交付） |
| `SPIKE_RESULTS.md` | 2026-07-26 | async-trait/net-deps 验证结论，已纳入 TECHNICAL_DESIGN 选型 |
| `spikes/` | 2026-07-26 | 一次性验证程序（async-trait-test、net-deps-test），结论已固化 |

### `issues/archive-P-series/` — P 系列 issue（2026-07-27，已归档）

15 个 issue（P-01~P-15）+ 总审计 + README。覆盖初始 MVP 实现期的简化/设计漂移问题。大部分已被 G 系列与后续修复覆盖。

### `issues/archive-G-series/` — G 系列 issue（2026-07-29，已归档）

19 个 issue（G-01~G-19）+ GAP_ANALYSIS。状态：
- **已修复**：G-01（Noop 结构体）、G-02（会话空壳）、G-03（SSE 事件）、G-04（假工具）、G-07（双熔断器）、G-08（并发安全）、G-09（injection panic）、G-15（多租户）、G-17（黑盒覆盖）、G-18（UI 交互）、G-19（KG 协同）
- **v9 已修复**：G-05（MCP→D-01）、G-06（Swarm→T-01/T-02 BaseAgent::run + decompose_goal 已实现）、G-10（Skill→D-07）、G-14（记忆→D-05 SqliteMemoryEngine）、G-16（错误恢复→E-04 + E-07 部分）
- **v9 仍存在**：G-11（compact）→部分修复；G-12（LlmPrejudge→T-03 灰区违规）；G-13（感知→E-06 LSP 诚实回退，但完整 LSP 未实现）

> **当前问题追踪**：以 `docs/audit/ALFRED_AUDIT.md` §8 的残留问题清单为准（E-07 / T-03 / L-01 / N-01 / N-04）。

---

## 文档维护规则

1. **新增审计/对比报告**：放入 `docs/audit/`，文件名含版本号（如 `_v8`），并在本索引登记
2. **旧报告被取代时**：移动到 `docs/archive/audit-reports/`，在本索引登记归档原因
3. **issue 关闭后**：移动到对应 `issues/archive-*-series/` 目录
4. **CLAUDE.md §1.5 违规清单**：随修复进展更新，引用最新审计报告（勿引用已归档的 CROSS_ANALYSIS_REPORT）
5. **唯一事实来源**：设计看 `ARCHITECTURE.md`/`TECHNICAL_DESIGN.md`，现状问题看 `docs/audit/` 最新报告
