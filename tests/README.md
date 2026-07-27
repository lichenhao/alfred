# alfred 黑盒测试 + Benchmark 套件

四层测试体系（对标 metacodes L1-L4 + cc 集成测试），外加 benchmark 评分层。

| 层 | 目录 | 命令 | 时长 | 说明 |
|---|---|---|---|---|
| L1 单元 | 各 crate `src/**/*.rs` 内 `#[cfg(test)]` | `cargo test --workspace` | < 15s | 290+ 测试，覆盖核心逻辑 |
| L2 集成 | 各 crate `tests/*.rs` | `cargo test --workspace` | < 15s | 跨模块集成（perception/sandbox/verification/server） |
| L3 黑盒 | `tests/blackbox/*.rs` | `cargo test --test blackbox` | < 30s | 端到端：SDK 构建→引擎启动→工具执行→记忆→验证 |
| L4 Benchmark | `tests/bench/` | `cargo bench` | 可选 | 性能评分：感知/记忆/沙箱/编排 vs metacodes/pi |

## 评分维度（vs metacodes / pi）

| 维度 | 权重 | alfred | metacodes | pi | 说明 |
|---|---|---|---|---|---|
| 编译时间 | 10% | ?s | ?s | ?s | `cargo build --release` / `zig build -Doptimize=ReleaseFast` |
| 测试数量 | 10% | 290+ | 220+ | N/A | 纯数量对比 |
| 测试覆盖 | 15% | ?% | ?% | N/A | 核心路径覆盖率 |
| Agent Loop 延迟 | 15% | ?ms | ?ms | ?ms | 单 turn 状态机推进延迟 |
| 感知延迟 | 10% | ?ms | ?ms | N/A | 符号提取/AST/callgraph |
| 记忆延迟 | 10% | ?ms | ?ms | N/A | recall/store/upsert |
| 沙箱延迟 | 5% | ?ms | ?ms | N/A | 危险模式检测 |
| 工具执行 | 10% | ?ms | ?ms | ?ms | Bash/Read/Write/Edit 并行 |
| 系统提示词 | 5% | 8 section | 8 section | N/A | cc/metacodes 一致性 |
| 事件溯源 | 5% | ✅ | ✅ | ❌ | EventSink + replay |
| 记忆持久化 | 5% | SQLite WAL | bincode+json | JSONL | 崩溃恢复 |

## 运行

```bash
# 全量测试（L1+L2+L3）
cargo test --workspace

# 仅黑盒测试（L3）
cargo test --test blackbox

# Benchmark（L4）
cargo bench
```