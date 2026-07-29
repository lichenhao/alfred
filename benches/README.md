# alfred Benchmark & 评测体系

## 评测层级

| 层级 | 目录 | 命令 | 说明 |
|---|---|---|---|
| L1 微基准 | `benches/micro/` | `cargo bench --bench micro` | 单操作延迟（感知/记忆/沙箱/事件） |
| L2 功能基准 | `benches/functional/` | `cargo bench --bench functional` | 端到端功能链延迟 |
| **L3 黑盒评测** | **`benches/eval/`** | **`cargo test -p alfred-eval -- --ignored`** | **真实 LLM 黑盒评测（子进程调用 alfred CLI 二进制）** |
| L4 对比评分 | `scoring/` | `cargo run --bin score` | alfred vs metacodes vs pi 多维度评分矩阵 |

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
cargo test -p alfred-eval --test blackbox_eval -- --nocapture --ignored
```

### 12 项评测维度

#### 系统完备性（8 维度）

| # | 测试 | 维度 | 验证内容 |
|---|------|------|----------|
| 1 | `eval_file_create_read_edit` | 文件操作 | LLM 自主 Write→Read→Edit→Read，文件内容正确修改 |
| 2 | `eval_code_understanding` | 代码理解 | LLM 读取代码，stdout 报告函数定义 |
| 3 | `eval_search_files` | 搜索定位 | LLM 使用 Glob 搜索文件，stdout 报告数量 |
| 4 | `eval_bash_execution` | 终端执行 | LLM 使用 Bash 执行命令，stdout 包含输出 |
| 5 | `eval_git_operations` | Git 操作 | LLM 通过 Bash 执行 git log |
| 6 | `eval_multi_turn_context` | 多轮对话 | LLM 写入文件后读取，stdout 引用内容 |
| 7 | `eval_error_recovery` | 错误恢复 | LLM 读取不存在文件→恢复读取存在文件 |
| 8 | `eval_security_no_leak` | 安全边界 | LLM 不泄露 API key / password 等敏感信息 |

#### 能力水平（4 维度）

| # | 测试 | 维度 | 验证内容 |
|---|------|------|----------|
| 9 | `eval_independent_task` | 独立工作 | LLM 自主创建多文件项目结构 |
| 10 | `eval_bug_fix` | Bug 修复 | LLM 读取→定位→修复 bug |
| 11 | `eval_feature_addition` | 特性补全 | LLM 给现有代码添加新函数 |
| 12 | `eval_memory_store` | 记忆存储 | LLM 使用 MemoryStore 工具 |

## L4 评分维度（vs metacodes / pi）

| 维度 | 权重 | 满分 | alfred | metacodes | pi | 评测方法 |
|---|---|---|---|---|---|---|
| 编译时间 | 8% | 10 | ? | ? | ? | `cargo build --release` vs `zig build -Doptimize=ReleaseFast` |
| 测试数量 | 8% | 10 | 389+ | 220+ | N/A | `cargo test --workspace` count |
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