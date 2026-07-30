# alfred Benchmark & 评测体系

## 评测层级

| 层级 | 目录 | 命令 | 说明 |
|---|---|---|---|
| **L3 黑盒评测** | **`benches/eval/`** | **`cargo test -p alfred-eval`** | **真实 LLM 黑盒评测（子进程调用 alfred CLI 二进制）** |

> L1 单元/L2 集成测试在各 crate 内（`cargo test --workspace`），L4 对比评分见 `docs/audit/` 对比报告。

## L3 黑盒评测（`benches/eval/`）

### 评测方法论

**纯黑盒**：通过子进程调用 `alfred` CLI 二进制（项目构建产出物），不引用任何 alfred 内部 crate。

```
评测测试
  → 子进程 alfred -p "prompt" --cwd <tmpdir>
    → AnthropicProvider (从 ~/.alfred/config.toml 配置)
      → 真实 LLM API (SSE stream)
        → LLM 自主决策工具调用
          → 真实文件系统/Shell 执行
```

### 配置

配置文件 `~/.alfred/config.toml`（不提交到仓库，防泄漏）：

```toml
[llm]
base_url = "https://napi.metask-ai.com"
model = "glm-5.2"
auth_mode = "bearer"            # "bearer" (OAuth) 或 "api_key"
token_env = "ALFRED_LLM_TOKEN"  # token 从环境变量读取
profile_id = "411"              # 可选，bearer 模式
```

模板见 `benches/eval/config.example.toml`。

### 验证方式

- **工作目录文件**：验证 LLM 实际创建/修改的文件内容
- **stdout 输出**：验证 LLM 的文本回复
- **退出码**：验证 alfred 进程正常退出

不检查内部状态、事件链、日志——纯黑盒。

### 运行

```bash
# 1. 构建 alfred 二进制
cargo build

# 2. 配置 LLM
cp benches/eval/config.example.toml ~/.alfred/config.toml
# 编辑 ~/.alfred/config.toml 填入真实端点

# 3. 设置 token 环境变量
export ALFRED_LLM_TOKEN="your-token"

# 4. 运行评测
cargo test -p alfred-eval --test blackbox_eval -- --nocapture
```

### 测试文件

| 文件 | 内容 |
|---|---|
| `tests/blackbox_eval.rs` | 12 维度系统完备性 + 能力水平评测（子进程 CLI） |
| `tests/e2e_llm_forensics.rs` | LLM 端到端取证 |
| `tests/server_eval.rs` | Server 模式 HTTP/SSE 评测 |

## 黑盒铁律

详见 `CLAUDE.md` §2。核心：`benches/eval/Cargo.toml` 的 `[dependencies]` 不允许出现任何 `alfred-*` crate。
