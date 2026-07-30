# audit/ — 审计与对比文档索引

> 本目录存放 alfred 项目的审计报告与跨产品对比分析。

---

## 当前活动文档

| 文档 | 用途 |
|---|---|
| **[ALFRED_AUDIT.md](./ALFRED_AUDIT.md)** | **alfred 最新审查报告**（唯一权威问题追踪）。基于 HEAD `4e3d70b` 源码核验，含 E/D/T 问题清单 + 集成度评分卡 + 修复优先级。CLAUDE.md §1.5 引用此文档。 |
| [AGENT_PRODUCT_COMPARISON.md](./AGENT_PRODUCT_COMPARISON.md) | 五项目设计对比（metacodes/forgecode/pi/claude-code），13 大类 80+ 子项能力矩阵。设计决策参考。 |
| [AGENT_KERNEL_COMPARISON.md](./AGENT_KERNEL_COMPARISON.md) | v6 内核深度对比 + 谎言检测（L 系列）+ §10 跨项目深度能力嗅探（30+ 项）。历史溯源参考。 |

## 已归档审计报告

历史版本（v1~v7）已移至 `docs/archive/audit-reports/`，仅作历史追溯，**不作当前事实来源**：

- `ALFRED_INTEGRATED_AUDIT_v7.md` — v7 综合审查（E/D/T 问题清单，已被当前 `ALFRED_AUDIT.md` 核验取代）
- `SELF_AUDIT_2026-07-29.md` / `SELF_AUDIT_v3.md` — 早期自审（G 系列，大部分已修复）
- `AUDIT_REVIEW_2026-07-27.md` / `AUDIT_REVIEW_v2.md` — P 系列审计
- `GAP_ANALYSIS.md` / `CROSS_ANALYSIS_REPORT.md` — 早期 gap 分析

## 问题编号体系

当前使用三系列编号（定义于 `ALFRED_AUDIT.md`）：

| 系列 | 含义 | 当前状态 |
|---|---|---|
| **E-xx** | 实现错误（逻辑错误，非缺失） | 6/6 已修复 ✅ |
| **D-xx** | 实装但未接入生产路径（死代码） | 4/7 已接入，3 项残留 |
| **T-xx** | 诚实 `todo!()` 阻塞核心功能 | 0/3，3 项残留 |

历史编号（已归档，不再使用）：G-xx（v6/v7）、P-xx（初始 MVP 期）、L-xx（v6 谎言检测）。
