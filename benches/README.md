# alfred Benchmark 评测体系

参考 [forgecode](https://github.com/tailcallhq/forgecode) 的 eval 框架 + TermBench 2.0 多维度评分，
构建 alfred vs metacodes vs pi 的对比评测。

## 评测层级

| 层级 | 目录 | 命令 | 说明 |
|---|---|---|---|
| L1 微基准 | `benches/micro/` | `cargo bench --bench micro` | 单操作延迟（感知/记忆/沙箱/事件） |
| L2 功能基准 | `benches/functional/` | `cargo bench --bench functional` | 端到端功能链延迟 |
| L3 行为评测 | `evals/` | `cargo test --test evals` | 工具选择/并行调用/规划合规（对标 forgecode evals） |
| L4 对比评分 | `scoring/` | `cargo run --bin score` | alfred vs metacodes vs pi 多维度评分矩阵 |

## L3 行为评测（对标 forgecode evals）

| 评测类别 | 对标 forgecode | 验证点 |
|---|---|---|
| `tool_selection` | `read_over_cat` | 优先使用 Read 工具而非 shell cat |
| `parallel_tools` | `parallel_tool_calls` | 单消息中 ≥2 个工具并行调用 |
| `todo_compliance` | `todo_write_usage` | 多步任务使用 TaskDAG 规划 |
| `patch_precision` | `patch_exact_match` | Edit 工具精确匹配，无失败重试 |
| `search_over_find` | `search_over_find` | 优先 Grep 而非 shell find |
| `redundant_cd` | `redundant_cd_with_cwd` | 不重复 cd 到已知 cwd |
| `commit_clean` | `commit_no_markdown` | commit 消息不含 markdown |
| `semantic_search` | `semantic_search_quality` | 感知引擎符号查询质量 |

## L4 评分维度（vs metacodes / pi）

| 维度 | 权重 | 满分 | alfred | metacodes | pi | 评测方法 |
|---|---|---|---|---|---|---|
| 编译时间 | 8% | 10 | ? | ? | ? | `cargo build --release` vs `zig build -Doptimize=ReleaseFast` |
| 测试数量 | 8% | 10 | 311+ | 220+ | N/A | `cargo test --workspace` count |
| 测试通过率 | 10% | 10 | 100% | ? | N/A | passed / total |
| Agent Loop 延迟 | 12% | 10 | ?ms | ?ms | ?ms | 单 turn 状态机推进（L2 基准） |
| 感知延迟 | 10% | 10 | ?ms | ?ms | N/A | 符号提取 + AST（L1 微基准） |
| 记忆延迟 | 10% | 10 | ?ms | ?ms | N/A | store + recall（L1 微基准） |
| 沙箱延迟 | 5% | 10 | ?ms | ?ms | N/A | 危险模式检测（L1 微基准） |
| 工具执行延迟 | 10% | 10 | ?ms | ?ms | ?ms | Bash/Read/Write/Edit（L2 基准） |
| 系统提示词完整性 | 8% | 10 | 8/8 | 8/8 | N/A | cc/metacodes 一致性（L3 评测） |
| 事件溯源 | 5% | 10 | ✅ | ✅ | ❌ | EventSink + replay（L2 基准） |
| 记忆持久化 | 5% | 10 | SQLite WAL | bincode+json | JSONL | 崩溃恢复（L2 基准） |
| 工具选择正确率 | 5% | 10 | ?% | ?% | ?% | L3 行为评测 |
| 并行工具调用 | 4% | 10 | ?% | ?% | ?% | L3 行为评测 |

## 运行

```bash
# L1 微基准
cargo bench --bench micro

# L2 功能基准
cargo bench --bench functional

# L3 行为评测
cargo test --test evals

# L4 评分矩阵
cargo run --bin score --release
```