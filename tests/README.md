# alfred 测试套件

四层测试体系（对标 metacodes L1-L4 + cc 集成测试）。

| 层 | 目录 | 命令 | 说明 |
|---|---|---|---|
| L1 单元 | 各 crate `src/**/*.rs` 内 `#[cfg(test)]` | `cargo test --workspace` | 核心逻辑（~290 测试函数） |
| L2 集成 | 各 crate `tests/*.rs` + `tests/*.rs` | `cargo test --workspace` | 跨模块集成 |
| L3 黑盒 | `benches/eval/tests/*.rs` | `cargo test -p alfred-eval` | 端到端：子进程 `alfred -p` + reqwest SSE + 文件系统断言（不依赖任何 `alfred-*` crate） |
| L4 真实 LLM | `tests/real_llm_blackbox_tests.rs` + `tests/evaluation_suite_tests.rs` | 需 `ANTHROPIC_API_KEY` | 真实 LLM 端到端验证 |

## 运行

```bash
# 全量测试（L1+L2）
cargo test --workspace

# 仅黑盒测试（L3）
cargo test -p alfred-eval

# 真实 LLM 测试（L4，需 API key）
ANTHROPIC_API_KEY=sk-... cargo test --test real_llm_blackbox_tests
ANTHROPIC_API_KEY=sk-... cargo test --test evaluation_suite_tests
```

## 黑盒测试铁律

详见 `CLAUDE.md` §2。核心：`benches/eval/Cargo.toml` 的 `[dependencies]` 不允许出现任何 `alfred-*` crate。
