# alfred — 技术方案设计

> 对应文档：`ARCHITECTURE.md`（架构设计）。本文档是其技术落地实现方案，到可直接写代码的粒度。
>
> **技术选型**：Rust Edition 2024 / MSRV 1.85 / axum / serde + bincode / tokio。
> **覆盖内容**：各 crate Cargo.toml + feature 矩阵 / 核心数据结构实现设计 / 时序图 + 状态转换图 / 测试策略 + 验收用例。

---

## 目录

1. [技术选型总表](#1-技术选型总表)
2. [各 crate Cargo.toml + feature 矩阵](#2-各-crate-cargotoml--feature-矩阵)
3. [核心数据结构实现设计](#3-核心数据结构实现设计)
4. [时序图 + 状态转换图](#4-时序图--状态转换图)
5. [测试策略 + 验收用例](#5-测试策略--验收用例)

---

## 1. 技术选型总表

| 领域 | 选型 | 版本约束 | 选型理由 |
|---|---|---|---|
| Rust edition | 2024 | MSRV 1.85 | 原生 async fn in trait（去 async-trait 宏）、let-else、GATs 成熟 |
| 异步运行时 | tokio | 1.x | multi-thread（server）/ current-thread（CLI）双模式 |
| HTTP server | axum | 0.8+ | tokio 原生、tower 中间件、SSE/WS 原生、与 reqwest/hyper 同源 |
| HTTP client | reqwest | 0.12+ | LLM Provider 请求（SSE 流式、连接池、rustls） |
| HTTP/3（QUIC） | quinn + h3 + h3-quinn | 0.11+/0.0.8+ | 非 LLM 网络请求优先 HTTP/3，高性能低延迟 |
| HTTP/2 底层 | hyper + hyper-util | 1.x | HTTP/3 不可用时降级 HTTP/2 |
| 网络调度 | tower + governor | 0.5+/0.10+ | 限流/超时/重试/并发控制，防网络风暴 |
| 序列化（JSON） | serde + serde_json | 1.x | API 边界（HTTP/配置/Schema） |
| 序列化（二进制） | bincode | 2.x | session 持久化、KG 存储、高性能 |
| 异步 trait | 原生 async fn in trait（Edition 2024） | — | 无 async-trait 宏开销；对 Send 约束需 `trait_variant` 或显式标注 |
| 配置 | toml + serde | 0.8+ | 人类可读配置文件 |
| 配置热重载 | notify | 6.x | 跨平台 fs 监听 |
| 日志/tracing | tracing + tracing-subscriber | 0.1+ | 结构化日志、span、NDJSON 导出 |
| 并发原语 | dashmap / parking_lot | — | 高并发 HashMap / RwLock |
| arena | bumpalo | 3.x | per-turn arena 分配 |
| SQLite | rusqlite | 0.31+ | KG / session 持久化，bundled feature |
| 向量索引 | hnsw_rs | 0.3+ | 纯 Rust HNSW，无外部依赖 |
| AST | tree-sitter + tree-sitter-bash 等 | 0.22+ | 命令沙箱 AST 分析 + 多语言 AST 感知 |
| LSP | lsp-types + tower-lsp（server 侧可选） | 0.95+ | LSP 协议类型 |
| CLI | clap | 4.x | derive 模式参数解析 |
| TUI | ratatui | 0.28+ | 差分渲染、跨平台 |
| gRPC（可选） | prost + tonic | — | feature gate，server crate 可选 |
| token 估算 | 自研 | — | ASCII/CJK 校准启发式 |
| MCP | 自研 JSON-RPC client | — | stdio/SSE/HTTP/WS transport |
| 错误 | thiserror + anyhow | — | thiserror（库错误 enum）/ anyhow（边界转换） |
| UUID | uuid | 1.x | SessionId/TaskId/AskId |
| 时间 | chrono | 0.4+ | 时间戳 |
| channel | tokio::sync | — | mpsc/oneshot/broadcast |

### async fn in trait 策略（Edition 2024）

Edition 2024 支持原生 `async fn` in trait，但有 Send 约束限制。策略：

- **core trait**（Provider/Tool/MemoryEngine 等）：使用原生 `async fn`，标注 `#[trait_variant::make(Send)]` 生成 Send 变体，供跨线程使用。
- **若 trait_variant 不稳定**：退回 `async-trait` 宏，仅对热路径（Provider::stream）用手动 `Pin<Box<dyn Future>>` 返回类型优化。
- **实现侧**：impl 时正常 `async fn`，宏自动处理。

```rust
// core trait 示例（Edition 2024 原生 async trait）
pub trait Provider: Send + Sync {
    fn stream(
        &self,
        req: &ProviderRequest,
        ctx: &ProviderCtx,
    ) -> impl Future<Output = Result<ProviderStream, ProviderError>> + Send;
}
```

> 若 `impl Trait` in trait 的 Send 推断不稳定，退回：
```rust
#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    async fn stream(&self, req: &ProviderRequest, ctx: &ProviderCtx)
        -> Result<ProviderStream, ProviderError>;
}
```

技术设计中统一用 `async-trait` 宏写法标注（最稳），实现时可按 Edition 2024 能力去除宏。

---

## 2. 各 crate Cargo.toml + feature 矩阵

### 2.1 Workspace 根 Cargo.toml

```toml
[workspace]
resolver = "2"
members = [
    "crates/alfred-proto",
    "crates/alfred-config",
    "crates/alfred-core",
    "crates/alfred-permission",
    "crates/alfred-sandbox",
    "crates/alfred-memory",
    "crates/alfred-perception",
    "crates/alfred-verification",
    "crates/alfred-infra",
    "crates/alfred-tools",
    "crates/alfred-extensions",
    "crates/alfred-swarm",
    "crates/alfred-server",
    "crates/alfred-cli",
    "crates/alfred-sdk",
]

[workspace.package]
edition = "2024"
rust-version = "1.85"
license = "MIT"

[workspace.dependencies]
# 共享依赖版本锁定
serde = { version = "1", features = ["derive"] }
serde_json = "1"
bincode = "2"
tokio = { version = "1", features = ["full"] }
async-trait = "0.1"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["json", "env-filter"] }
thiserror = "2"
anyhow = "1"
uuid = { version = "1", features = ["v4", "serde"] }
chrono = { version = "0.4", features = ["serde"] }
dashmap = "6"
parking_lot = "0.12"
reqwest = { version = "0.12", features = ["rustls-tls", "stream"] }
# HTTP/3 + HTTP/2 高性能网络层（非 LLM 请求用，见 §3.8 网络层）
quinn = { version = "0.11", features = ["rustls", "runtime-tokio"] }  # QUIC 实现（HTTP/3 传输层）
h3 = "0.0.8"                # HTTP/3 协议层
h3-quinn = "0.0.10"          # h3 + quinn 集成
hyper = { version = "1", features = ["full"] }  # HTTP/2 底层
hyper-util = { version = "0.1", features = ["tokio"] }
tower = { version = "0.5", features = ["limit", "timeout", "retry", "buffer"] }  # 限流/超时/重试中间件
governor = "0.10"             # GCRA 速率限制（通用限流库）
tower-governor = "0.8"       # tower 中间件 governor 集成（axum/hyper 用）
axum = { version = "0.8", features = ["ws"] }
notify = "7"
toml = "0.8"
clap = { version = "4", features = ["derive"] }
ratatui = "0.28"
rusqlite = { version = "0.31", features = ["bundled"] }
bincode = "2"
bumpalo = "3"
futures = "0.3"
```

### 2.2 各 crate Cargo.toml

#### alfred-proto

```toml
[package]
name = "alfred-proto"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true

[dependencies]
serde = { workspace = true }
serde_json = { workspace = true }
bincode = { workspace = true }
uuid = { workspace = true }
chrono = { workspace = true }
thiserror = { workspace = true }

[features]
default = []
grpc = ["dep:prost", "dep:tonic"]  # 可选 gRPC 类型
```

#### alfred-config

```toml
[package]
name = "alfred-config"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
serde = { workspace = true }
serde_json = { workspace = true }
toml = { workspace = true }
notify = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
parking_lot = { workspace = true }

[features]
default = []
```

#### alfred-core

```toml
[package]
name = "alfred-core"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
async-trait = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
futures = { workspace = true }
tracing = { workspace = true }
tokio = { workspace = true }  # 仅 sync 原语（CancellationToken/mpsc/oneshot/broadcast）
thiserror = { workspace = true }
uuid = { workspace = true }
chrono = { workspace = true }
parking_lot = { workspace = true }
dashmap = { workspace = true }
bumpalo = { workspace = true }

[dev-dependencies]
tokio = { workspace = true, features = ["test-util"] }

# 铁律：禁止依赖任何 infra/sandbox/memory/perception/verification/tools crate
```

#### alfred-permission

```toml
[package]
name = "alfred-permission"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
async-trait = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
parking_lot = { workspace = true }
globset = "0.4"  # glob 模式匹配
```

#### alfred-sandbox

```toml
[package]
name = "alfred-sandbox"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
async-trait = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
tree-sitter = "0.22"

[features]
default = ["bash-ast"]
bash-ast = ["dep:tree-sitter-bash"]
powershell-ast = ["dep:tree-sitter-powershell"]

[dependencies.tree-sitter-bash]
version = "0.22"
optional = true

[dependencies.tree-sitter-powershell]
version = "0.22"
optional = true
```

#### alfred-memory

```toml
[package]
name = "alfred-memory"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
async-trait = { workspace = true }
rusqlite = { workspace = true }
hnsw_rs = "0.3"
serde = { workspace = true }
serde_json = { workspace = true }
bincode = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
parking_lot = { workspace = true }
uuid = { workspace = true }
chrono = { workspace = true }

[features]
default = ["sqlite"]
sqlite = []
vector = []  # 启用 hnswlib 向量索引
```

#### alfred-perception

```toml
[package]
name = "alfred-perception"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
async-trait = { workspace = true }
tree-sitter = "0.22"
lsp-types = "0.95"
tokio = { workspace = true }  # LSP 子进程通信
thiserror = { workspace = true }
tracing = { workspace = true }
parking_lot = { workspace = true }

[features]
default = ["rust", "bash", "typescript"]
rust = ["dep:tree-sitter-rust"]
bash = ["dep:tree-sitter-bash"]
typescript = ["dep:tree-sitter-typescript"]
python = ["dep:tree-sitter-python"]
go = ["dep:tree-sitter-go"]

# tree-sitter 语言依赖（optional）
[dependencies.tree-sitter-rust]
version = "0.22"
optional = true
# ...同理 bash/typescript/python/go
```

#### alfred-verification

```toml
[package]
name = "alfred-verification"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
async-trait = { workspace = true }
tokio = { workspace = true }  # 子进程执行检查命令
thiserror = { workspace = true }
tracing = { workspace = true }
```

#### alfred-infra

```toml
[package]
name = "alfred-infra"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
alfred-config = { path = "../alfred-config" }
async-trait = { workspace = true }
# LLM Provider 请求（SSE streaming，用 reqwest HTTP/1.1+HTTP/2）
reqwest = { workspace = true }
# 非 LLM 网络 IO（WebFetch/WebSearch/MCP HTTP，优先 HTTP/3 → HTTP/2 降级）
quinn = { workspace = true }
h3 = { workspace = true }
h3-quinn = { workspace = true }
hyper = { workspace = true }
hyper-util = { workspace = true }
# 线程池负载调度 + 限流防网络风暴
tower = { workspace = true }
governor = { workspace = true }
tower-governor = { workspace = true }
tokio = { workspace = true }
rusqlite = { workspace = true }
dashmap = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
bincode = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
parking_lot = { workspace = true }
uuid = { workspace = true }
chrono = { workspace = true }

[features]
default = ["anthropic", "sqlite-session", "h3"]
anthropic = []
openai = []
gemini = []
bedrock = []
ollama = []
sqlite-session = []
file-session = []
mcp = []
oauth = []
h3 = []  # HTTP/3 支持（非 LLM 网络请求）
```

#### alfred-tools

```toml
[package]
name = "alfred-tools"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
alfred-permission = { path = "../alfred-permission" }
alfred-sandbox = { path = "../alfred-sandbox" }
alfred-memory = { path = "../alfred-memory" }
alfred-perception = { path = "../alfred-perception" }
alfred-verification = { path = "../alfred-verification" }
alfred-infra = { path = "../alfred-infra" }
async-trait = { workspace = true }
tokio = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
uuid = { workspace = true }
```

#### alfred-extensions

```toml
[package]
name = "alfred-extensions"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
alfred-tools = { path = "../alfred-tools" }
serde = { workspace = true }
serde_json = { workspace = true }
toml = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
notify = { workspace = true }  # 插件热加载
```

#### alfred-swarm

```toml
[package]
name = "alfred-swarm"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
alfred-tools = { path = "../alfred-tools" }
alfred-memory = { path = "../alfred-memory" }
alfred-verification = { path = "../alfred-verification" }
async-trait = { workspace = true }
tokio = { workspace = true }
dashmap = { workspace = true }
parking_lot = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
uuid = { workspace = true }
chrono = { workspace = true }
```

#### alfred-server

```toml
[package]
name = "alfred-server"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
alfred-config = { path = "../alfred-config" }
alfred-infra = { path = "../alfred-infra" }
alfred-tools = { path = "../alfred-tools" }
alfred-swarm = { path = "../alfred-swarm" }
axum = { workspace = true }
tokio = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
dashmap = { workspace = true }
parking_lot = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
uuid = { workspace = true }

[features]
default = []
grpc = ["dep:tonic", "dep:prost"]
```

#### alfred-cli

```toml
[package]
name = "alfred-cli"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
alfred-config = { path = "../alfred-config" }
alfred-infra = { path = "../alfred-infra" }
alfred-tools = { path = "../alfred-tools" }
alfred-extensions = { path = "../alfred-extensions" }
clap = { workspace = true }
tokio = { workspace = true }
ratatui = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
tracing = { workspace = true }
anyhow = { workspace = true }
```

#### alfred-sdk

```toml
[package]
name = "alfred-sdk"
version = "0.1.0"
edition.workspace = true

[dependencies]
alfred-proto = { path = "../alfred-proto" }
alfred-core = { path = "../alfred-core" }
alfred-config = { path = "../alfred-config" }
alfred-infra = { path = "../alfred-infra" }
alfred-tools = { path = "../alfred-tools" }
alfred-permission = { path = "../alfred-permission" }
alfred-sandbox = { path = "../alfred-sandbox" }
alfred-memory = { path = "../alfred-memory" }
alfred-perception = { path = "../alfred-perception" }
alfred-verification = { path = "../alfred-verification" }

[features]
default = ["full"]
full = []
minimal = []  # 仅 core + proto，用户自行注入实现
```

### 2.3 Feature 矩阵（编译裁剪）

| Feature | 影响 crate | 说明 |
|---|---|---|
| `anthropic` | infra | 启用 Anthropic provider |
| `openai` | infra | 启用 OpenAI provider |
| `gemini` | infra | 启用 Gemini provider |
| `sqlite-session` | infra | 启用 sqlite session store |
| `file-session` | infra | 启用 file session store |
| `mcp` | infra | 启用 MCP client |
| `oauth` | infra | 启用 OAuth auth |
| `h3` | infra | 启用 HTTP/3 支持（非 LLM 网络请求优先 QUIC） |
| `grpc` | server, proto | 启用 gRPC transport |
| `bash-ast` | sandbox | 启用 Bash AST 分析 |
| `powershell-ast` | sandbox | 启用 PowerShell AST |
| `vector` | memory | 启用 hnswlib 向量索引 |
| `rust`/`bash`/`typescript`/`python`/`go` | perception | 启用对应语言 AST+LSP |
| `full` | sdk | 全部默认 feature |
| `minimal` | sdk | 仅 core+proto |

---

## 3. 核心数据结构实现设计

### 3.1 alfred-proto

#### 模块文件树
```
alfred-proto/src/
├── lib.rs            # re-export
├── message.rs        # Message, ContentBlock, Role
├── event.rs          # AgentEvent
├── tool.rs           # ToolDefinition, ToolInput, ToolResult, ToolUpdate, ToolCall
├── permission.rs     # PermissionRequest, PermissionDecision, PermissionRule, PermissionScope
├── ui.rs             # UiRequest, UiResponse, 6 种交互面板 request/response（§6.13）
├── session.rs        # SessionId, SessionMeta, SessionFilter, SuspendInfo
├── usage.rs          # Usage, TokenBudget
├── stream.rs         # StreamChunk, StopReason, CacheBreakpoint
├── model.rs          # ModelDesc, ModelTier, ModelCaps, Pricing, ThinkingSpec, ThinkingLevel, ThinkingParams
├── error.rs          # ErrorKind + 各子 enum
├── task.rs           # TaskId, TaskNode, TaskStatus, DagId, ProposedPlan, PlanStep, CommittedPlan
├── memory.rs         # MemoryId, MemoryEntry, MemoryEntity, MemoryRelation, RecallScope, ScoredEntity
└── verification.rs   # AcceptanceSpec, VerificationResult, Evidence, VerificationRequest
```

#### 关键实现细节

```rust
// message.rs
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
    #[serde(default)]
    pub interrupted: bool,
    pub metadata: Option<MessageMetadata>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum ContentBlock {
    Text(String),
    ToolUse { id: String, name: String, input: serde_json::Value },
    ToolResult { tool_use_id: String, content: Vec<ContentBlock>, is_error: bool },
    Image { media_type: String, data: Vec<u8> },
    Thinking(String),
}

// event.rs — AgentEvent 16 变体，每个含 serde 标注
// error.rs — 分层错误
#[derive(Debug, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum ErrorKind {
    #[error("provider error: {0}")]
    Provider(ProviderError),
    #[error("tool error: {0}")]
    Tool(ToolError),
    // ...
}

// bincode 持久化：Message/Session 直接 bincode 序列化
// JSON 边界：AgentEvent/ProviderRequest serde_json
```

### 3.2 alfred-config

#### 模块文件树
```
alfred-config/src/
├── lib.rs            # ConfigEngine trait + re-export
├── engine.rs         # DefaultConfigEngine 实现
├── schema.rs         # AlfredConfig + 子 config struct + #[config] derive 宏辅助
├── source.rs         # ConfigSource struct + 加载
├── merge.rs          # 合并逻辑（last-wins / deny-first / array-concat）
├── env.rs            # ENV_REGISTRY + env 解析
├── migration.rs      # ConfigMigration trait + 迁移链
└── watch.rs          # notify 热重载
```

#### 核心实现：DefaultConfigEngine

```rust
pub struct DefaultConfigEngine {
    sources: Vec<ConfigSource>,               // 按 priority 排序
    merged: parking_lot::RwLock<serde_json::Value>,
    watchers: parking_lot::RwLock<HashMap<String, Vec<Arc<dyn Fn(ConfigValue) + Send + Sync>>>>,
    internal_writes: AtomicBool,
    _notify_handle: Option<notify::RecommendedWatcher>,
}

impl DefaultConfigEngine {
    pub fn load(config_dir: &Path, cli_overrides: serde_json::Value) -> Result<Self, ConfigError> {
        // 1. 按优先级表加载 6 层 source（defaults/user/project/local/env/cli）
        // 2. 运行迁移链
        // 3. merge（按字段 merge 语义）
        // 4. 启动 notify watcher
    }

    fn merge_field(&self, key: &str, values: Vec<(u32, serde_json::Value)>) -> serde_json::Value {
        // 检查 schema 的 #[config(sensitive, merge)] 标注
        // sensitive: 只取 trusted=true 的最高优先级
        // merge=deny_first: 任一 deny 即 deny
        // 普通: last-wins
        // 数组: concat by priority
    }
}
```

#### 合并算法

```
merge(key, [(priority, value)]):
  schema = get_schema(key)
  match schema:
    sensitive=true:
      trusted_values = filter(trusted=true)
      if merge == "deny_first":
        if any(deny) → Deny
        else → last-wins among trusted
      else → last-wins among trusted
    sensitive=false:
      if is_array:
        concat by priority (high first)
      else:
        last-wins
```

### 3.3 alfred-core

#### 模块文件树
```
alfred-core/src/
├── lib.rs                 # re-export 全部 trait + type
├── provider.rs            # Provider trait + ProviderRegistry + ProviderRequest/Ctx/Caps
├── model.rs               # ModelCatalog + ModelRouter + ModelDesc + ThinkingSpec（§6.17）
├── tool.rs                # Tool trait + ToolRegistry + ToolDefinition/Input/Result/Update
├── capability.rs          # Capabilities struct + SubagentSpec + clone_for_subagent
├── session.rs             # SessionStore trait + Session + Conversation + Message + SessionHandle
├── permission.rs          # PermissionEngine trait + PermissionRequest/Decision/Rule
├── sandbox.rs             # SandboxEngine trait + AccessMode/CommandSpec/SandboxProfile
├── memory.rs              # MemoryEngine trait + MemoryEntry/Entity/Relation/RecallScope
├── perception.rs          # PerceptionEngine trait + Symbol/Location/Diagnostic/AstTree/DepGraph
├── verification.rs        # VerificationEngine trait + AcceptanceSpec/Check/Result/Evidence
├── hook.rs                # Hook trait + HookRegistry + HookOutcome/StopOutcome
├── compactor.rs           # Compactor trait + TokenBudget
├── ui.rs                  # UiSink trait + UiRequest/UiResponse 协议（§6.13）
├── mcp.rs                 # McpRegistry trait + McpServerConfig/Transport
├── fs.rs                  # FileSystem trait
├── shell.rs               # Shell trait
├── exec_env.rs            # ExecutionEnv trait
├── agent_loop.rs          # AgentLoop + LoopOptions + AgentStream
├── prompt.rs              # PromptRegistry + PromptSection trait + PromptConfig + PromptCtx
├── event.rs               # re-export alfred-proto::AgentEvent
├── error.rs               # re-export + core 特有错误
├── injection.rs           # InjectionChannels + SteerRequest + QueueMode + SteerPropagation
└── fuse.rs               # ZeroGainTracker + SameToolErrorTracker + CostBudgetGuard
```

#### ModelRouter 实现核心

```rust
/// build_request 阶段的 model + thinking 解析
pub fn resolve_model(
    router: &ModelRouter,
    opts: &LoopOptions,
    conv_tokens: u32,
) -> ResolvedModel {
    // 1. 显式指定优先
    let model_id = if let Some(m) = &opts.model {
        m.clone()
    } else if let Some(cat) = &opts.task_category {
        // 2. task_routing
        router.config.task_routing.get(cat).cloned()
            .unwrap_or_else(|| router.config.default_model.clone())
    } else if router.config.complexity_routing.enabled {
        // 3. complexity_routing
        let complexity = router.config.complexity_routing.assessor.assess(opts);
        router.config.complexity_routing.rules.iter()
            .find(|r| r.complexity == complexity)
            .map(|r| r.model.clone())
            .unwrap_or_else(|| router.config.default_model.clone())
    } else {
        router.config.default_model.clone()
    };

    let desc = router.catalog.get(&model_id)
        .expect("catalog must contain resolved model");

    // thinking_level 解析
    let level = if let Some(tl) = &opts.thinking_level {
        tl.clone()
    } else if router.config.complexity_routing.enabled {
        // complexity routing 启用时，用评估结果的 rule 中声明的 thinking
        let complexity = router.config.complexity_routing.assessor.assess(opts);
        router.config.complexity_routing.rules.iter()
            .find(|r| r.complexity == complexity)
            .map(|r| r.thinking.clone())
            .unwrap_or_else(|| desc.thinking.default_level.clone())
    } else {
        desc.thinking.default_level.clone()
    };
    let clamped = desc.thinking.clamp_level(level);
    let thinking_params = desc.thinking.resolve(clamped);

    // model_switch_compact 检查
    let needs_switch_compact = conv_tokens > desc.context_window.saturating_sub(desc.max_output_tokens);

    ResolvedModel { model_id, thinking: thinking_params, max_tokens: desc.max_output_tokens, needs_switch_compact }
}

/// 运行中切换 model（/model 命令或 SDK 调用）
pub async fn switch_model(
    sess: &Arc<RwLock<Session>>,
    router: &ModelRouter,
    new_model: &str,
) -> Result<(), Error> {
    let prev = sess.read().current_model();
    let prev_window = router.catalog.get(&prev).map(|d| d.context_window).unwrap_or(0);
    let new_desc = router.catalog.get(new_model).ok_or(Error::ModelNotFound)?;
    // model_switch_compact: 大窗→小窗时先用旧模型 compact
    if prev_window > new_desc.context_window {
        run_model_switch_compact(sess, &prev, new_desc).await?;
    }
    sess.write().set_current_model(new_model);
    Ok(())
}
```

#### AgentLoop 实现核心

```rust
pub fn run(
    sess: Arc<RwLock<Session>>,
    provider: Arc<dyn Provider>,
    tools: Arc<ToolRegistry>,
    caps: Capabilities,
    ui: Arc<dyn UiSink>,
    router: Arc<ModelRouter>,
    opts: LoopOptions,
) -> AgentStream {
    Box::pin(async_stream::try_stream! {
        let mut zero_gain = ZeroGainTracker::new(opts.max_same_tool_error);
        let mut same_error = SameToolErrorTracker::new(opts.max_same_tool_error);
        let mut cost_guard = CostBudgetGuard::new(opts.cost_budget_usd);
        let mut iterations = 0u32;
        let mut continuations = 0u32;
        let mut pending_tool_updates: Vec<ToolUpdate> = Vec::new();

        'outer: loop {
            // [continue 1] INTER-TURN GAP
            if caps.cancel.is_cancelled() { break; }
            cost_guard.check()?;  // [熔断3]
            if iterations >= opts.max_iterations { break; }  // [熔断4]

            // drain steer + next_turn
            let steer_msgs = drain_steer(&sess, &caps, &ui).await?;
            drain_next_turn(&sess, &caps).await?;

            // apply pending tool_updates（inter-turn gap 安全应用）
            if !pending_tool_updates.is_empty() {
                tools.apply_updates(std::mem::take(&mut pending_tool_updates));
            }

            // runAutoCompactIfNeeded
            run_auto_compact(&sess, &caps, &opts).await?;

            // build_request（通过 ModelRouter 解析 model + thinking）
            let resolved = resolve_model(&router, &opts, conv_tokens);
            if resolved.needs_switch_compact {
                run_model_switch_compact(&sess, &opts.model, &resolved).await?;
            }
            let req = build_request(&sess, &caps, &opts, &resolved, &ui).await?;

            // provider.stream [IN-STREAM]
            let stream = provider.stream(&req, &ProviderCtx {
                cancel: caps.cancel.clone(),
                usage_sink: Arc::new(SessionUsageSink::new(sess.clone())),
                trace_span: tracing::span!(tracing::Level::INFO, "provider_stream"),
            }).await?;

            let mut assistant_msg = Message::assistant_empty();
            let mut tool_calls: Vec<ToolCall> = Vec::new();
            let mut interrupted = false;

            // 消费 stream
            tokio::pin!(stream);
            while let Some(chunk) = stream.next().await {
                match tokio::select! {
                    chunk = stream.next() => chunk,
                    _ = caps.cancel.cancelled() => { interrupted = true; break; }
                } {
                    Ok(StreamChunk::TextDelta(t)) => {
                        assistant_msg.append_text(&t);
                        yield AgentEvent::MessageDelta { text: t };
                    }
                    Ok(StreamChunk::ToolUseComplete { id, name, input }) => {
                        tool_calls.push(ToolCall { id, name, input });
                    }
                    Ok(StreamChunk::Stop(reason)) => { /* parse stop */ }
                    // ...
                    Err(e) => { /* [continue 7] error_recovery */ }
                }
            }

            if interrupted {
                assistant_msg.interrupted = true;
                sess.write().append_message(assistant_msg).await;
                // drain interrupt text
                let interrupt_text = caps.session.injection().interrupt_text().await;
                sess.write().append_message(Message::user(interrupt_text)).await;
                yield AgentEvent::InterruptProcessed { text: interrupt_text };
                continue 'outer;  // [continue 1]
            }

            // parse stop → 7 分支
            // ... (按架构 §7.2 状态机实现)

            // [continue 6] has_pending_tool_use
            if !tool_calls.is_empty() {
                // 流式已执行的只读工具跳过，串行执行非并发安全工具
                for call in &tool_calls {
                    let result = if !tools.get(&call.name).unwrap().is_concurrency_safe() {
                        let r = execute_tool(call, &tools, &caps, &ui).await?;
                        if !r.tool_updates.is_empty() {
                            pending_tool_updates.extend(r.tool_updates.clone());
                        }
                        yield AgentEvent::ToolResult(r.clone());
                        sess.write().append_message(Message::tool_result(r.clone())).await;
                        r
                    } else {
                        // 流式已执行，result 已在 streaming 阶段 yield
                        continue;
                    };
                    // 熔断检查
                    zero_gain.check(call, &result)?;
                    same_error.check(call, &result)?;
                }
                iterations += 1;
                continue 'outer;  // 回到 [continue 1]
            }

            // end_turn + no tool_use → on_stop → verification → Done
            // ...
        }
    })
}
```

#### ToolRegistry 并发安全实现

```rust
pub struct ToolRegistry {
    tools: dashmap::DashMap<String, Arc<dyn Tool>>,
    version: AtomicU64,
}

impl ToolRegistry {
    /// 读：并发安全（DashMap 读锁）
    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).map(|e| e.value().clone())
    }

    /// 写：仅在 inter-turn gap 调用（无并发工具执行）
    pub fn apply_updates(&self, updates: Vec<ToolUpdate>) {
        let v = self.version.fetch_add(1, Ordering::SeqCst);
        tracing::info!(version = v, "applying {} tool updates", updates.len());
        for update in updates {
            match update {
                ToolUpdate::Add { name, tool, .. } => { self.tools.insert(name, tool); }
                ToolUpdate::Remove(name) => { self.tools.remove(&name); }
            }
        }
    }
}
```

#### Capabilities::clone_for_subagent

```rust
impl Capabilities {
    pub fn clone_for_subagent(&self, spec: &SubagentSpec) -> Capabilities {
        Capabilities {
            fs: spec.work_dir.as_ref()
                .map(|d| Arc::new(SandboxedFs::new(self.fs.clone(), d.clone())) as Arc<dyn FileSystem>)
                .unwrap_or_else(|| self.fs.clone()),
            shell: if spec.allow_shell { self.shell.clone() }
                   else { Arc::new(NoShell) as Arc<dyn Shell> },
            session: Arc::new(SubSession::new(self.session.clone())),
            permission: Arc::new(SubPermission::new(self.permission.clone(), &spec.permission_mode)),
            cancel: CancellationToken::new(),  // 新 token，父 cancel 级联
            // perception/memory/verification/mcp/hooks/config 继承
            ..self.clone()
        }
    }
}
```

### 3.4 alfred-permission

#### DefaultPermissionEngine

```rust
pub struct DefaultPermissionEngine {
    rules: parking_lot::RwLock<Vec<PermissionRule>>,
    always_allow_store: parking_lot::RwLock<HashSet<RuleKey>>,  // 持久化
}

impl PermissionEngine for DefaultPermissionEngine {
    async fn check(&self, req: &PermissionRequest, caps: &Capabilities) -> Result<PermissionDecision, PermissionError> {
        // 1. always_allow_store 命中 → Allow
        // 2. 规则匹配（deny-first：任一 deny 即 deny）
        // 3. tool.check_permission（tool 级钩子）
        // 4. 沙箱策略评估（caps.sandbox.validate_*）
        // 5. UiSink::interact(PermissionAsk)（交互确认）
        //    → AlwaysAllow → 写 always_allow_store
    }
}
```

#### 规则匹配

```rust
fn match_rules(rules: &[PermissionRule], req: &PermissionRequest) -> PermissionDecision {
    // deny-first：先扫所有 deny
    for r in rules {
        if r.scope == req.scope && globset::Glob::new(&r.pattern).unwrap().is_match(&req.target) {
            if matches!(r.decision, PermissionDecision::Deny { .. }) {
                return r.decision.clone();
            }
        }
    }
    // 再扫 allow
    for r in rules {
        if r.scope == req.scope && matches!(r.decision, PermissionDecision::Allow) && is_match(&r.pattern, &req.target) {
            return PermissionDecision::Allow;
        }
    }
    PermissionDecision::Ask  // 默认 ask
}
```

### 3.5 alfred-sandbox

#### DefaultSandboxEngine

```rust
pub struct DefaultSandboxEngine {
    config: SandboxConfig,
    bash_parser: Option<tree_sitter::Parser>,  // feature gate
}

impl SandboxEngine for DefaultSandboxEngine {
    async fn validate_command(&self, cmd: &CommandSpec) -> Result<(), SandboxError> {
        // 1. unescape 修复（B1 转义绕过）
        let normalized = normalize_escapes(&cmd.program, &cmd.args);
        // 2. tree-sitter AST 分析
        let tree = self.bash_parser.as_ref()
            .ok_or(SandboxError::AstUnavailable)?
            .parse(&normalized_to_string(&normalized), None)
            .ok_or(SandboxError::ParseFailed)?;
        // 3. dangerousPatterns 检查
        check_dangerous_patterns(&tree)?;
        // 4. hasActualOperatorNodes 消除 find -exec 误报
        // 5. quoteContext + compoundStructure 检查
        Ok(())
    }

    async fn validate_path(&self, path: &Path, mode: AccessMode) -> Result<(), SandboxError> {
        let canonical = path.canonicalize().map_err(|_| SandboxError::PathNotFound)?;
        // realpath 归一化防软链穿越
        // denyWrite 优先覆盖
        // protected paths 永远 ask（返回 Err 触发 permission ask）
        match mode {
            AccessMode::Write => {
                if self.config.deny_write_patterns.iter().any(|p| glob_match(p, &canonical)) {
                    return Err(SandboxError::DeniedWrite(canonical));
                }
            }
            _ => {}
        }
        Ok(())
    }
}
```

### 3.6 alfred-memory

#### KG 存储 schema（SQLite）

```sql
-- 实体表
CREATE TABLE entities (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,          -- Concept/Decision/File/Api/Pattern/Pitfall/Task
    content TEXT NOT NULL,
    metadata TEXT,               -- JSON
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    superseded_by TEXT           -- supersedes 边标记旧实体过时
);

-- 关系表
CREATE TABLE relations (
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    kind TEXT NOT NULL,          -- DependsOn/Calls/Implements/Contradicts/Supersedes/PartOf
    FOREIGN KEY (from_id) REFERENCES entities(id),
    FOREIGN KEY (to_id) REFERENCES entities(id),
    PRIMARY KEY (from_id, to_id, kind)
);

-- 任务 DAG 表
CREATE TABLE task_nodes (
    id TEXT PRIMARY KEY,
    dag_id TEXT NOT NULL,
    text TEXT NOT NULL,
    status TEXT NOT NULL,        -- Pending/InProgress/Done/Failed
    deps TEXT,                   -- JSON array of task ids
    assigned_agent TEXT,
    created_at TEXT NOT NULL
);

-- 自管记忆表（AutoMem）
CREATE TABLE auto_memories (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    content TEXT NOT NULL,
    source_session TEXT NOT NULL,
    confidence REAL DEFAULT 0.5,
    created_at TEXT NOT NULL
);

-- BM25 全文索引
CREATE VIRTUAL TABLE entities_fts USING fts5(content, content='entities');
CREATE VIRTUAL TABLE auto_memories_fts USING fts5(content, content='auto_memories');
```

#### kg_scoped_recall 实现

```rust
async fn kg_scoped_recall(&self, query: &str, scope: &RecallScope) -> Result<Vec<ScoredEntity>, MemoryError> {
    // 1. BM25 全文检索 entities_fts + auto_memories_fts
    let bm25_results = self.conn.query(
        "SELECT id, content, bm25(entities_fts) as score FROM entities_fts WHERE entities_fts MATCH ? ORDER BY score LIMIT ?",
        [query, scope.max_results]
    )?;
    // 2. 向量检索（feature=vector 时）
    #[cfg(feature = "vector")]
    let vec_results = self.hnsw.search(&embed(query), scope.max_results);
    // 3. 合并 + 相关性门（绝对地板 + 相对衰减）
    let mut scored = merge_results(bm25_results, vec_results);
    scored.retain(|s| s.score >= scope.min_score);
    scored = apply_decay(scored, scope.decay_factor);
    // 4. 截断
    scored.truncate(scope.max_results);
    Ok(scored)
}
```

#### compact 投影式实现

```rust
pub async fn compact_with_summary(
    conv: &mut Conversation,
    caps: &Capabilities,
) -> Result<Usage, CompactError> {
    // 1. forked agent 生成 9 段摘要
    let summary = generate_summary(conv, caps).await?;
    // 2. 任务锚：获取 in_progress 任务
    let anchors = build_task_anchors(conv, caps).await?;
    // 3. 纯投影：boundary 推进（原始不删）
    let old_boundary = conv.boundary;
    conv.boundary = conv.messages.len() - anchors.keep_count;
    // 4. 标记任务锚
    for idx in &anchors.indices {
        conv.task_anchors.insert(*idx);
    }
    // 5. 插入 summary 为 system message（在 boundary 位置）
    conv.messages.insert(conv.boundary, Message::system(summary));
    // 6. clearToolResultAt：boundary 前的 tool_result 原地替换为摘要
    for i in 0..conv.boundary {
        if let Some(ContentBlock::ToolResult { .. }) = conv.messages[i].content.first() {
            conv.messages[i].content = vec![ContentBlock::Text("（已压缩）".into())];
        }
    }
    Ok(summary_usage)
}
```

### 3.7 alfred-verification

#### 确定性检查执行

```rust
pub async fn verify(&self, spec: &AcceptanceSpec, caps: &Capabilities) -> Result<VerificationResult, VerificationError> {
    let mut evidence = Vec::new();
    // 1. 确定性硬门（并行）
    let hard_results = futures::future::join_all(
        spec.hard_gates.iter().map(|check| check.run(caps))
    ).await;
    for (check, result) in spec.hard_gates.iter().zip(hard_results) {
        let r = result?;
        evidence.push(Evidence {
            check_name: check.name().to_string(),
            passed: r.passed,
            output: r.output,
            artifacts: r.artifacts,
        });
        // deterministic veto：任一 fail → 立即返回 Fail
        if check.is_deterministic() && !r.passed {
            return Ok(VerificationResult::Fail {
                evidence,
                reason: format!("hard gate '{}' failed", check.name()),
            });
        }
    }
    // 2. VerificationAgent（可选）
    if spec.verification_agent {
        let verdict = run_verification_agent(spec, caps).await?;
        if verdict == "FAIL" {
            return Ok(VerificationResult::Fail { evidence, reason: "verification agent FAIL".into() });
        }
    }
    // 3. LLM judge（可选，非 veto）
    if let Some(judge) = &spec.judge {
        let judge_verdict = run_judge(judge, &evidence, caps).await?;
        if judge_verdict == "FAIL" {
            return Ok(VerificationResult::Fail { evidence, reason: "judge FAIL".into() });
        }
    }
    Ok(VerificationResult::Pass { evidence })
}
```

#### TestCheck 实现

```rust
pub struct TestCheck { pub command: String }

#[async_trait::async_trait]
impl AcceptanceCheck for TestCheck {
    fn name(&self) -> &str { "test" }
    fn is_deterministic(&self) -> bool { true }  // veto 权

    async fn run(&self, caps: &Capabilities) -> Result<CheckResult, VerificationError> {
        let output = caps.shell.execute(
            &CommandSpec { program: "sh".into(), args: vec!["-c".into(), self.command.clone()] },
            &ShellOpts::default(),
        ).await?;
        Ok(CheckResult {
            passed: output.exit_code == 0,
            output: output.stdout + &output.stderr,
            artifacts: vec![],
        })
    }
}
```

### 3.8 alfred-infra

#### 网络层设计（HTTP/3 优先 + 线程池负载调度防网络风暴）

> **设计动机（review 修订）**：非 Agent LLM 的网络 IO（WebFetch/WebSearch/MCP HTTP/Browser）应优先用 HTTP/3/HTTP/2 等高性能协议，且需要整体线程池负载调度规避网络风暴。LLM Provider 请求（SSE streaming）仍用 reqwest（HTTP/1.1+HTTP/2），因为 provider API 兼容性和 SSE 长连接稳定性更可控。

```rust
/// 非线程 LLM 网络请求的统一客户端（WebFetch/WebSearch/MCP HTTP）
pub struct NetClient {
    /// HTTP/3 客户端（QUIC + h3，优先使用）
    h3_client: Option<h3_quinn::Connection>,
    /// HTTP/2 客户端（HTTP/3 不可用时降级）
    h2_client: hyper_util::client::legacy::Client<
        hyper_util::rt::TokioExecutor,
        hyper::body::Incoming,
    >,
    /// reqwest 客户端（HTTP/1.1 最终降级，兼容性兜底）
    h1_client: reqwest::Client,
    /// 线程池负载调度器（限流 + 并发控制 + 优先级队列）
    scheduler: NetScheduler,
    /// 协议偏好顺序
    protocol_preference: ProtocolPreference,
}

pub enum ProtocolPreference {
    /// HTTP/3 → HTTP/2 → HTTP/1.1 逐级降级（默认）
    PreferH3,
    /// 仅 HTTP/2（某些环境 QUIC 被防火墙阻断）
    H2Only,
    /// 仅 HTTP/1.1（最大兼容性）
    H1Only,
}

impl NetClient {
    pub async fn fetch(&self, req: NetRequest) -> Result<NetResponse, NetError> {
        // 1. 通过 scheduler 获取并发许可（防网络风暴）
        let permit = self.scheduler.acquire(req.priority).await?;
        // 2. 按协议偏好发起请求
        let resp = match self.protocol_preference {
            ProtocolPreference::PreferH3 => self.fetch_h3_fallback(&req).await,
            ProtocolPreference::H2Only => self.fetch_h2(&req).await,
            ProtocolPreference::H1Only => self.fetch_h1(&req).await,
        };
        // 3. 释放许可
        drop(permit);
        resp
    }

    /// HTTP/3 → HTTP/2 → HTTP/1.1 逐级降级
    async fn fetch_h3_fallback(&self, req: &NetRequest) -> Result<NetResponse, NetError> {
        // 尝试 HTTP/3（QUIC）
        if let Some(h3) = &self.h3_client {
            match self.try_h3(h3, req).await {
                Ok(resp) => return Ok(resp),
                Err(NetError::H3Unavailable) => {
                    tracing::info!("HTTP/3 不可用，降级到 HTTP/2");
                }
                Err(e) => return Err(e),
            }
        }
        // 降级到 HTTP/2
        match self.try_h2(req).await {
            Ok(resp) => Ok(resp),
            Err(NetError::H2Unavailable) => {
                tracing::info!("HTTP/2 不可用，降级到 HTTP/1.1");
                self.fetch_h1(req).await
            }
            Err(e) => Err(e),
        }
    }
}

pub struct NetRequest {
    pub url: String,
    pub method: HttpMethod,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub priority: NetPriority,
    pub timeout: Duration,
}

/// 网络请求优先级（影响调度顺序）
pub enum NetPriority {
    /// 用户触发的 WebFetch/WebSearch（高优先级，用户在等）
    UserInitiated,
    /// 后台 MCP 轮询/心跳（低优先级）
    Background,
    /// 感知系统索引抓取（中优先级）
    Perception,
}
```

**线程池负载调度（防网络风暴）**：

```rust
/// 网络调度器——基于 tower 中间件栈
pub struct NetScheduler {
    /// 并发许可池（Semaphore，限制同时活跃连接数）
    concurrency_limit: Arc<tokio::sync::Semaphore>,
    /// per-host 并发限制（防单 host 风暴）
    per_host_limits: DashMap<String, Arc<tokio::sync::Semaphore>>,
    /// 速率限制（governor，全局 RPS 上限）
    rate_limiter: Arc<governor::RateLimiter<RateLimitKey>>,
    /// 优先级队列（高优先级请求插队）
    priority_queue: tokio::sync::Mutex<BinaryHeap<PriorityEntry>>,
    /// 全局配置
    config: NetSchedulerConfig,
}

pub struct NetSchedulerConfig {
    /// 全局最大并发连接数（default 64）
    pub max_concurrent: usize,
    /// per-host 最大并发数（default 8，防单 host 风暴）
    pub max_per_host: usize,
    /// 全局 RPS 上限（default 100）
    pub max_rps: u32,
    /// 退避策略：429/503 时自动退避
    pub backoff: BackoffConfig,
    /// 请求超时（default 30s）
    pub default_timeout: Duration,
}

pub struct BackoffConfig {
    pub base: Duration,          // 500ms
    pub max: Duration,           // 32s
    pub retry_after_header: bool, // 优先尊重 Retry-After
    pub max_retries: u32,         // 3
}

impl NetScheduler {
    pub async fn acquire(&self, priority: NetPriority) -> Result<NetPermit, NetError> {
        // 1. 速率限制检查（governor）
        self.rate_limiter.check_n(1)?;
        // 2. 全局并发许可
        let global = self.concurrency_limit.acquire().await?;
        // 3. per-host 并发许可（按 url host 分桶）
        let host = extract_host(&req.url);
        let host_sem = self.per_host_limits
            .entry(host.clone())
            .or_insert_with(|| Arc::new(Semaphore::new(self.config.max_per_host)))
            .clone();
        let per_host = host_sem.acquire().await?;
        // 4. 优先级队列（高优先级先获取许可）
        // ...
        Ok(NetPermit { global, per_host })
    }
}
```

**网络风暴防护策略**：
- **全局并发上限**（64）：防止 agent 短时间内发起过多请求耗尽 fd/内存。
- **per-host 并发上限**（8）：防止单一域名被轰炸（被 ban/IP 封锁）。
- **速率限制**（100 RPS）：全局 token bucket，平滑请求速率。
- **指数退避**：429/503 自动退避 + Retry-After 优先。
- **优先级调度**：用户触发的请求 > 感知系统 > 后台任务。
- **熔断器**：某 host 连续失败 5 次 → 熔断 60s（借鉴 circuit breaker 模式）。
- **连接复用**：HTTP/2 多路复用 + HTTP/3 QUIC 连接池，减少握手开销。

#### AnthropicProvider

```rust
pub struct AnthropicProvider {
    client: reqwest::Client,  // 共享连接池
    api_key: Option<String>,  // 构造时绑定（单租户）或 None（多租户用 credential）
}

#[async_trait::async_trait]
impl Provider for AnthropicProvider {
    async fn stream(&self, req: &ProviderRequest, ctx: &ProviderCtx) -> Result<ProviderStream, ProviderError> {
        let api_key = match &req.credential {
            Credential::ApiKey(k) => k.clone(),
            Credential::None => self.api_key.clone().ok_or(ProviderError::NoCredential)?,
            _ => return Err(ProviderError::UnsupportedCredential),
        };
        // POST https://api.anthropic.com/v1/messages
        // SSE 流式解析 → StreamChunk
        let response = self.client
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&build_anthropic_body(req))
            .send().await?;
        // 解析 SSE 流
        Ok(Box::pin(parse_anthropic_sse(response, ctx)))
    }
}
```

#### SessionStore SQLite 实现

```rust
pub struct SqliteSessionStore {
    conn: parking_lot::Mutex<rusqlite::Connection>,
}

#[async_trait::async_trait]
impl SessionStore for SqliteSessionStore {
    async fn save(&self, sess: &Session) -> Result<(), SessionError> {
        let encoded = bincode::serialize(sess)?;  // bincode 二进制
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO sessions (id, data, updated_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![sess.id.to_string(), encoded, chrono::Utc::now()],
        )?;
        Ok(())
    }

    async fn load(&self, id: &SessionId) -> Result<Session, SessionError> {
        let conn = self.conn.lock();
        let data: Vec<u8> = conn.query_row(
            "SELECT data FROM sessions WHERE id = ?1",
            [id.to_string()],
            |row| row.get(0),
        )?;
        bincode::deserialize(&data).map_err(Into::into)
    }
}
```

### 3.9 alfred-swarm

#### GoalCommander 实现

```rust
pub struct GoalCommander {
    spec: GoalSpec,
    caps: Capabilities,
    battlefield: Arc<SharedBattlefield>,
}

impl GoalCommander {
    pub async fn run(self) -> AgentStream {
        Box::pin(async_stream::try_stream! {
            // 1. planner 分解 → TaskDAG
            let plan = self.decompose().await?;
            let committed = self.caps.memory.task_commit_dag(&plan).await?;
            // 2. 创建 AcceptanceSpec
            let acceptance = build_acceptance(&self.spec);
            // 3. 分派给 Officer
            let officer = OfficerAgent::new(committed.dag_id, self.battlefield.clone(), self.caps.clone());
            let mut officer_stream = officer.run();
            while let Some(event) = officer_stream.next().await {
                yield event?;
            }
            // 4. 最终验收
            let result = self.caps.verification.verify(&acceptance, &self.caps).await?;
            match result {
                VerificationResult::Pass { evidence } => {
                    yield AgentEvent::Done { evidence: Some(evidence) };
                }
                VerificationResult::Fail { reason, .. } => {
                    yield AgentEvent::Error { class: ErrorClass::Irreversible, message: reason, context: serde_json::Value::Null };
                }
                _ => {}
            }
        })
    }
}
```

---

### 3.10 alfred-tools（内置工具完整 schema）

> **设计参照**: metacodes-extract §8 (ToolEntry/InputSchema) + claude-code-extract §6 (input_schema 格式 + isConcurrencySafe/isReadOnly)

#### MVP 工具（Phase M6）

##### Read

```json
{
    "name": "Read",
    "description": "Reads a file from the local filesystem. You can access any file directly by using an absolute path. By default reads up to 2000 lines starting from the beginning. Supports offset/limit for targeted reading. Can read images (PNG/JPG/GIF/WebP), Jupyter notebooks (.ipynb), and PDF files.",
    "input_schema": {
        "type": "object",
        "properties": {
            "file_path": { "type": "string", "description": "The absolute path to the file to read" },
            "offset": { "type": "integer", "description": "The line number to start reading from (1-based)", "minimum": 1 },
            "limit": { "type": "integer", "description": "Maximum number of lines to read", "minimum": 1 }
        },
        "required": ["file_path"]
    }
}
```
- `is_read_only: true` / `is_concurrency_safe: true`
- `perception_category: Eye` / `cache_scope: Session`
- 权限 scope: `Read`

##### Edit

```json
{
    "name": "Edit",
    "description": "Performs exact string replacements in a single file. Provide old_string/new_string for a single edit, or edits for ordered multi-edit. The old_string must be unique unless replace_all is true.",
    "input_schema": {
        "type": "object",
        "properties": {
            "file_path": { "type": "string", "description": "The absolute path to the file to edit" },
            "old_string": { "type": "string", "description": "The exact string in the file to replace" },
            "new_string": { "type": "string", "description": "The replacement string" },
            "replace_all": { "type": "boolean", "description": "Replace all occurrences of old_string", "default": false },
            "edits": {
                "type": "array",
                "description": "Ordered edits to apply atomically within a single file",
                "items": {
                    "type": "object",
                    "properties": {
                        "old_string": { "type": "string" },
                        "new_string": { "type": "string" }
                    },
                    "required": ["old_string", "new_string"]
                }
            }
        },
        "required": ["file_path"]
    }
}
```
- `is_read_only: false` / `is_concurrency_safe: false`
- 权限 scope: `Write`
- 校验：old_string 必须唯一（除非 replace_all），不唯一时返回错误提示上下文

##### Bash

```json
{
    "name": "Bash",
    "description": "Executes a given shell command. Commands are analyzed for safety via tree-sitter AST before execution. Use for running tests, builds, git operations, and other CLI tasks.",
    "input_schema": {
        "type": "object",
        "properties": {
            "command": { "type": "string", "description": "The shell command to execute" },
            "timeout": { "type": "integer", "description": "Optional timeout in milliseconds", "default": 120000 },
            "run_in_background": { "type": "boolean", "description": "Run in background (returns task_id)", "default": false }
        },
        "required": ["command"]
    }
}
```
- `is_read_only: 动态判定`（命令含写操作 → false）
- `is_concurrency_safe: = is_read_only`（只读命令才并发）
- `perception_category: Tactile` / `cache_scope: None`
- 权限 scope: `Exec`
- 安全分析：tree-sitter AST + dangerousPatterns（Phase 5 sandbox crate 完成后）

##### Grep

```json
{
    "name": "Grep",
    "description": "Searches file contents using regular expressions. Built on ripgrep. Supports full regex syntax and various output modes.",
    "input_schema": {
        "type": "object",
        "properties": {
            "pattern": { "type": "string", "description": "Regular expression pattern to search for" },
            "path": { "type": "string", "description": "File or directory to search in", "default": "." },
            "glob": { "type": "string", "description": "Glob pattern to filter files (e.g., *.rs)" },
            "output_mode": { "type": "string", "enum": ["files_with_matches", "content", "count"], "default": "files_with_matches" },
            "-i": { "type": "boolean", "description": "Case-insensitive search", "default": false },
            "-n": { "type": "boolean", "description": "Show line numbers", "default": true },
            "-A": { "type": "integer", "description": "Lines after match" },
            "-B": { "type": "integer", "description": "Lines before match" },
            "-C": { "type": "integer", "description": "Lines of context" },
            "head_limit": { "type": "integer", "description": "Limit to first N matches" }
        },
        "required": ["pattern"]
    }
}
```
- `is_read_only: true` / `is_concurrency_safe: true`
- `perception_category: Eye` / `cache_scope: Session`
- 权限 scope: `Read`

##### Glob

```json
{
    "name": "Glob",
    "description": "Fast file pattern matching tool. Returns matching file paths sorted by modification time (newest first). Uses ripgrep's gitignore-style glob matching.",
    "input_schema": {
        "type": "object",
        "properties": {
            "pattern": { "type": "string", "description": "Glob pattern (e.g., **/*.rs, src/**/*.ts)" },
            "path": { "type": "string", "description": "Directory to search in", "default": "." }
        },
        "required": ["pattern"]
    }
}
```
- `is_read_only: true` / `is_concurrency_safe: true`
- `perception_category: Eye` / `cache_scope: Session`
- 权限 scope: `Read`

##### Write

```json
{
    "name": "Write",
    "description": "Writes a file to the local filesystem. Overwrites the file if it already exists. Creates parent directories as needed.",
    "input_schema": {
        "type": "object",
        "properties": {
            "file_path": { "type": "string", "description": "The absolute path to the file to write" },
            "content": { "type": "string", "description": "The content to write to the file" }
        },
        "required": ["file_path", "content"]
    }
}
```
- `is_read_only: false` / `is_concurrency_safe: false`
- 权限 scope: `Write`

#### 完整版工具（Phase 10）

##### Agent（spawn subagent）

```json
{
    "name": "Agent",
    "description": "Run a high-level agent delegation. The agent runs with its own context and tools, performing a bounded sub-task before returning its result. Set run_in_background=true for long-running tasks.",
    "input_schema": {
        "type": "object",
        "properties": {
            "description": { "type": "string", "description": "Short description for tracking and display" },
            "prompt": { "type": "string", "description": "The task for the agent to perform" },
            "model": { "type": "string", "description": "Model override (e.g., sonnet, opus, haiku)", "enum": ["sonnet", "opus", "haiku"] },
            "run_in_background": { "type": "boolean", "description": "Run in background, return immediately", "default": false }
        },
        "required": ["description", "prompt"]
    }
}
```
- `is_read_only: false` / `is_concurrency_safe: false`
- `tool_updates`: subagent 可注册新工具（`addedToolNames` 机制）
- `metadata`: `subagent_session_id`
- subagent `Capabilities` 通过 `clone_for_subagent` 裁剪（§6.3）

##### Task（任务管理）

```json
{
    "name": "TaskCreate",
    "description": "Create a task in the session todo list.",
    "input_schema": {
        "type": "object",
        "properties": {
            "subject": { "type": "string", "description": "Brief title" },
            "description": { "type": "string", "description": "Optional detailed description" },
            "activeForm": { "type": "string", "description": "Present continuous form shown while in_progress" }
        },
        "required": ["subject"]
    }
}
```

```json
{
    "name": "TaskUpdate",
    "description": "Update an existing task. Set status to deleted to hide it.",
    "input_schema": {
        "type": "object",
        "properties": {
            "taskId": { "type": "string", "description": "The task id to update" },
            "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "deleted"] },
            "subject": { "type": "string" },
            "description": { "type": "string" }
        },
        "required": ["taskId"]
    }
}
```

```json
{
    "name": "TaskList",
    "description": "List current session tasks. Deleted tasks are hidden by default.",
    "input_schema": { "type": "object", "properties": {} }
}
```

```json
{
    "name": "TaskGet",
    "description": "Retrieve a task by id.",
    "input_schema": {
        "type": "object",
        "properties": { "taskId": { "type": "string" } },
        "required": ["taskId"]
    }
}
```

##### PlanGate（计划模式）

```json
{
    "name": "EnterPlanMode",
    "description": "Transition into plan mode. Use when you want to outline a plan before taking action.",
    "input_schema": { "type": "object", "properties": {} }
}
```

```json
{
    "name": "ExitPlanMode",
    "description": "Exit plan mode and present the finalized plan for user approval.",
    "input_schema": {
        "type": "object",
        "properties": {
            "plan": { "type": "string", "description": "The plan content in markdown" }
        },
        "required": ["plan"]
    }
}
```
- `ExitPlanMode` 触发 `UiSink::interact(PlanApproval)`（§6.13.5）

##### MemoryStore

```json
{
    "name": "MemoryStore",
    "description": "Store a memory entry to the auto-managed memory (channel B). Auto-syncs to KG.",
    "input_schema": {
        "type": "object",
        "properties": {
            "kind": { "type": "string", "enum": ["Decision", "Pattern", "Pitfall", "ApiUsage", "Note"] },
            "content": { "type": "string", "description": "The memory content" },
            "id": { "type": "string", "description": "Stable ID for upsert (optional, auto-generated if omitted)" }
        },
        "required": ["kind", "content"]
    }
}
```

```json
{
    "name": "KgRecall",
    "description": "Recall memories from the knowledge graph by query.",
    "input_schema": {
        "type": "object",
        "properties": {
            "query": { "type": "string", "description": "Search query" },
            "max_results": { "type": "integer", "default": 5 }
        },
        "required": ["query"]
    }
}
```
- `is_read_only: true` / `is_concurrency_safe: true` / `deferred: true`

##### Verify

```json
{
    "name": "Verify",
    "description": "Run acceptance checks against the current state. Returns Pass/Fail/Inconclusive with evidence.",
    "input_schema": {
        "type": "object",
        "properties": {
            "checks": {
                "type": "array",
                "description": "Checks to run",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "command": { "type": "string", "description": "Shell command to run" },
                        "deterministic": { "type": "boolean", "default": true }
                    },
                    "required": ["name", "command"]
                }
            }
        },
        "required": ["checks"]
    }
}
```

##### WebSearch

```json
{
    "name": "WebSearch",
    "description": "Search the web for information. Uses HTTP/3 preferred NetClient.",
    "input_schema": {
        "type": "object",
        "properties": {
            "query": { "type": "string", "description": "Search query" },
            "allowed_domains": { "type": "array", "items": { "type": "string" } },
            "blocked_domains": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["query"]
    }
}
```
- `is_read_only: true` / `is_concurrency_safe: true` / `deferred: true`
- `perception_category: Ear` / 权限 scope: `Net`
- 走 `NetClient`（HTTP/3 优先，§3.8）

##### WebFetch

```json
{
    "name": "WebFetch",
    "description": "Fetches content from a URL, extracts readable text, and analyzes it per the provided prompt.",
    "input_schema": {
        "type": "object",
        "properties": {
            "url": { "type": "string", "description": "URL to fetch (http:// or https://)" },
            "prompt": { "type": "string", "description": "What to extract or analyze from the content" }
        },
        "required": ["url", "prompt"]
    }
}
```
- `is_read_only: true` / `is_concurrency_safe: true` / `deferred: true`
- `perception_category: Ear` / 权限 scope: `Net`
- 走 `NetClient`，限制 500KB response body

##### AskUserQuestion

```json
{
    "name": "AskUserQuestion",
    "description": "Ask the user one or more questions and wait for their response. Use to gather preferences or clarify ambiguous instructions.",
    "input_schema": {
        "type": "object",
        "properties": {
            "questions": {
                "type": "array",
                "minItems": 1,
                "maxItems": 4,
                "items": {
                    "type": "object",
                    "properties": {
                        "header": { "type": "string", "maxLength": 12, "description": "Short label (max 12 chars)" },
                        "question": { "type": "string", "description": "Complete question text" },
                        "options": {
                            "type": "array",
                            "minItems": 2,
                            "maxItems": 4,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "label": { "type": "string", "maxLength": 30 },
                                    "description": { "type": "string" }
                                },
                                "required": ["label", "description"]
                            }
                        },
                        "multiSelect": { "type": "boolean", "default": false }
                    },
                    "required": ["header", "question", "options"]
                }
            }
        },
        "required": ["questions"]
    }
}
```
- 触发 `UiSink::interact(UserQuestion)`（§6.13.4）

##### Skill

```json
{
    "name": "Skill",
    "description": "Execute a skill by name. Skills are local instructions stored in SKILL.md files.",
    "input_schema": {
        "type": "object",
        "properties": {
            "skill": { "type": "string", "description": "Skill name (e.g., commit, review-pr)" },
            "args": { "type": "string", "description": "Optional arguments for the skill" }
        },
        "required": ["skill"]
    }
}
```
- `deferred: true`（不进 system prompt，按需加载）

#### 工具并发安全矩阵

| 工具 | is_read_only | is_concurrency_safe | deferred | 权限 scope |
|---|---|---|---|---|
| Read | ✅ | ✅ | ❌ | Read |
| Grep | ✅ | ✅ | ❌ | Read |
| Glob | ✅ | ✅ | ❌ | Read |
| Edit | ❌ | ❌ | ❌ | Write |
| Write | ❌ | ❌ | ❌ | Write |
| Bash | 动态 | =is_read_only | ❌ | Exec |
| Agent | ❌ | ❌ | ❌ | — |
| Task* | ❌ | ❌ | ❌ | — |
| PlanGate | ❌ | ❌ | ❌ | — |
| MemoryStore | ❌ | ❌ | ❌ | — |
| KgRecall | ✅ | ✅ | ✅ | Read |
| Verify | ❌ | ❌ | ❌ | Exec |
| WebSearch | ✅ | ✅ | ✅ | Net |
| WebFetch | ✅ | ✅ | ✅ | Net |
| AskUserQuestion | ❌ | ❌ | ❌ | — |
| Skill | ❌ | ❌ | ✅ | — |

---

### 3.11 alfred-server（HTTP API 完整设计）

> **设计参照**: ARCHITECTURE.md §21 + claude-code-extract §8 (UI schema)

#### HTTP API 端点完整规格

| 方法 | 路径 | Request Body | Response | 说明 |
|---|---|---|---|---|
| POST | `/sessions` | `CreateSessionReq` | `SessionResp` (201) | 创建会话 |
| GET | `/sessions/:id` | — | `SessionResp` (200) | 获取会话状态 |
| DELETE | `/sessions/:id` | — | 204 | 结束会话 |
| POST | `/sessions/:id/messages` | `SendMessageReq` | SSE stream (200) | 发送消息，流式响应 |
| GET | `/sessions/:id/events` | — | WS stream (101) | 订阅事件流 |
| POST | `/sessions/:id/steer` | `SteerReq` | `AckResp` (202) | 追加需求（排队） |
| POST | `/sessions/:id/interrupt` | `InterruptReq` | `AckResp` (202) | 紧急中断 |
| POST | `/sessions/:id/followup` | `FollowUpReq` | `AckResp` (202) | Done 后续跑 |
| POST | `/sessions/:id/nextturn` | `NextTurnReq` | `AckResp` (202) | 下一轮输入 |
| POST | `/sessions/:id/continue` | `ContinueReq` | SSE stream (200) | 中断恢复续跑 |
| POST | `/sessions/:id/respond` | `RespondReq` | `AckResp` (200) | 交互面板回执 |
| GET | `/sessions/:id/suspend` | — | `SuspendInfoResp` (200) | 获取挂起状态 |
| POST | `/goals` | `GoalSpec` | `GoalResp` (201) | 创建 goal |
| GET | `/goals/:id/events` | — | SSE stream (200) | goal 进度 |
| GET | `/goals/:id/evidence` | — | `EvidenceResp` (200) | 验收证据 |
| POST | `/swarms` | `SwarmSpec` | `SwarmResp` (201) | 创建 swarm |
| GET | `/health` | — | `HealthResp` (200) | 健康检查 |

#### Request/Response Schema

```json
// CreateSessionReq
{
    "model": "claude-sonnet-4-20250514",  // optional
    "provider": "anthropic",               // optional
    "permission_preset": "standard",       // optional
    "acceptance_spec": { ... },            // optional
    "tenant_id": "string"                  // multi-tenant
}

// SessionResp
{
    "id": "uuid",
    "status": "running | suspended | done | error",
    "model": "claude-sonnet-4-20250514",
    "created_at": "ISO8601",
    "updated_at": "ISO8601"
}

// SendMessageReq
{
    "text": "user prompt text",
    "steer": false,          // true = 作为 steer 注入（不启动新 run）
    "task_category": null    // optional: 触发 task_routing
}

// SteerReq
{ "text": "追加需求文本", "propagate_to_subagent": false }

// InterruptReq
{ "text": "紧急纠正文本" }

// FollowUpReq / NextTurnReq
{ "text": "续跑/下一轮文本" }

// ContinueReq
{ "session_id": null }  // null = 当前 session，string = 指定 session

// RespondReq（交互面板回执，对应 §6.13 UiRequest/UiResponse）
{
    "request_id": "uuid",
    "response": {
        "Permission": { "action": "AllowOnce", "remember": false }
    }
}

// AckResp
{ "accepted": true }
```

#### SSE 事件类型 → AgentEvent 映射

SSE 事件名使用 snake_case，对应 `AgentEvent` enum 变体：

| SSE 事件名 | AgentEvent 变体 | data 字段 |
|---|---|---|
| `message_start` | `MessageStart` | `{ "role": "assistant" }` |
| `message_delta` | `MessageDelta` | `{ "text": "..." }` |
| `message_stop` | `MessageStop` | `{}` |
| `tool_call` | `ToolCall` | `{ "id": "...", "name": "...", "input": {...} }` |
| `tool_result` | `ToolResult` | `{ "tool_use_id": "...", "content": [...], "is_error": false }` |
| `ui_pending` | `UiPending` | `{ "panel": "PermissionAsk" }` |
| `task_start` | `TaskStart` | `{ "task_id": "..." }` |
| `task_progress` | `TaskProgress` | `{ "task_id": "...", "update": "..." }` |
| `task_done` | `TaskDone` | `{ "task_id": "..." }` |
| `task_failed` | `TaskFailed` | `{ "task_id": "...", "error": "..." }` |
| `verification_result` | `VerificationResult` | `{ "result": "Pass", "evidence": [...] }` |
| `memory_recall` | `MemoryRecall` | `{ "entries": [...] }` |
| `usage` | `Usage` | `{ "input": 1234, "output": 567, "cache_read": 890 }` |
| `steer_injected` | `SteerInjected` | `{ "text": "..." }` |
| `interrupt_processed` | `InterruptProcessed` | `{ "text": "..." }` |
| `followup_started` | `FollowUpStarted` | `{ "text": "..." }` |
| `continue_resumed` | `ContinueResumed` | `{ "interruption_point": "InStreamInterrupt" }` |
| `error` | `Error` | `{ "class": "Retryable", "message": "...", "context": {} }` |
| `done` | `Done` | `{ "evidence": [...] }` |
| `ui_request` | (UiSink::interact 触发) | `{ "request_id": "uuid", "panel": "PermissionAsk", "payload": {...} }` |

#### SSE 事件格式

```
event: message_delta
data: {"text":"Hello"}

event: tool_call
data: {"id":"call_001","name":"Read","input":{"file_path":"/src/main.rs"}}

event: ui_request
data: {"request_id":"uuid-001","panel":"PermissionAsk","payload":{"tool_name":"Bash","scope":"Exec","target":"cargo test","risk_level":"Low","options":[...]}}

event: done
data: {"evidence":[]}
```

#### ErrorClass → HTTP Status 映射

| ErrorClass | HTTP Status | 说明 |
|---|---|---|
| `Retryable` | 503 | 服务暂不可用，建议重试 |
| `ContextOverflow` | 413 | 上下文溢出（compact 后仍超限） |
| `MaxOutputTokens` | 413 | 输出 token 超限 |
| `FallbackModel` | 503 | 已切换 fallback model |
| `StreamingFailure` | 502 | streaming 失败已降级 |
| `Irreversible` | 500 | 不可恢复错误 |
| `NeedsUserIntervention` | 409 | 需要用户介入（权限/suspend） |
| `ModelNotFound` | 404 | model id 无法解析 |
| `NoCredential` | 401 | 缺少 API key |
| `UnsupportedCredential` | 401 | 凭证类型不支持 |
| `RateLimited` | 429 | 被上游 provider 限流 |
| `BudgetExceeded` | 402 | 预算耗尽 |
| `MaxIterationsExceeded` | 408 | 迭代上限（超时语义） |

#### ServerUiSink 实现要点

```rust
pub struct ServerUiSink {
    sse_tx: broadcast::Sender<SseEvent>,
    pending: DashMap<String, oneshot::Sender<UiResponse>>,  // request_id → sender
    timeouts: DashMap<String, tokio::time::Sleep>,
}

#[async_trait]
impl UiSink for ServerUiSink {
    async fn emit(&self, event: &AgentEvent) {
        let _ = self.sse_tx.send(SseEvent::from_agent_event(event));
    }

    async fn interact(&self, req: &UiRequest) -> UiResponse {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.insert(request_id.clone(), tx);

        // SSE 推送 ui_request 事件
        let _ = self.sse_tx.send(SseEvent {
            event: "ui_request".into(),
            data: serde_json::json!({
                "request_id": request_id,
                "panel": req.panel_name(),
                "payload": req,
            }),
        });

        // 超时降级（§6.13.9）
        let timeout = req.default_timeout();
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => UiResponse::Cancelled { reason: CancelReason::Disconnected },
            Err(_) => {
                self.pending.remove(&request_id);
                req.timeout_fallback()  // 面板特定的降级
            }
        }
    }
}
```

#### 多租户隔离

```rust
pub struct SessionManager {
    tenants: DashMap<TenantId, TenantState>,
}

struct TenantState {
    quota: Quota,  // max_sessions / max_tokens_per_min / max_concurrent
    sessions: DashMap<SessionId, Arc<RwLock<Session>>>,
    net_scheduler: Arc<NetScheduler>,  // per-tenant 网络配额
}
```

---

### 3.12 alfred-cli（TUI 布局 + slash command）

> **设计参照**: pi-extract §5 (ExtensionUIContext) + metacodes-extract §7 (slash commands)

#### CLI 模式

```
alfred                          # 交互 TUI 模式（默认）
alfred -p "prompt text"         # headless 模式（单次执行）
alfred -p "prompt" --model X    # headless 指定 model
alfred --continue               # 恢复最近 session
alfred --continue <session_id>  # 恢复指定 session
alfred --resume <session_id>    # --continue 别名
alfred --record cassette.json   # 录制 cassette
alfred --replay cassette.json   # 回放 cassette
alfred --dump-prompt            # 导出 system prompt
alfred --dump-config            # 导出合并后配置
alfred --verbose                # 详细日志
alfred --profile                # 性能 profiling
alfred mcp-server               # 作为 MCP server 运行
```

#### TUI 布局（ratatui）

```
┌─────────────────────────────────────────────────────────┐
│ alfred · claude-sonnet-4 · context: 12K/200K (6%) ▒░░░░ │  ← 状态栏
├─────────────────────────────────────────────────────────┤
│                                                         │
│  User: 修复 src/parser.rs 中的编译错误                   │  ← 消息区
│                                                         │
│  alfred: 我来读取文件...                                 │
│  [Tool: Read src/parser.rs]                             │
│  发现 3 个编译错误：                                     │
│  1. 缺少 `;` (line 42)                                  │
│  ...                                                    │
│                                                         │
├─────────────────────────────────────────────────────────┤
│ > _                                                     │  ← 输入区
├─────────────────────────────────────────────────────────┤
│ tasks: 2/3 done · steer: 0 · /help for commands         │  ← 底栏
└─────────────────────────────────────────────────────────┘
```

**布局组件**：
- **状态栏**: model 名 + context 压力条 + session id
- **消息区**: 滚动消息列表（user/assistant/tool_call/tool_result）
- **输入区**: 多行文本输入（Enter 发送，Shift+Enter 换行）
- **底栏**: 任务进度 + steer 队列数 + 提示

**交互面板弹出**（覆盖消息区）：
- PermissionAsk: 工具名 + target + 风险等级 + 选项列表
- UserQuestion: 问题文本 + 选项列表（多选/单选）
- PlanApproval: 计划 markdown + 步骤摘要 + 选项
- FileEditor: 全屏编辑器（ratatui + syntect 语法高亮）

#### Slash Command 完整列表

| 命令 | 说明 | 来源 |
|---|---|---|
| `/help` | 显示可用命令 | 通用 |
| `/model <name>` | 切换 model（触发 model_switch_compact） | metacodes §3 |
| `/continue [session_id]` | 中断恢复续跑（§19.7） | alfred 新增 |
| `/resume <session_id>` | `/continue` 别名 | cc/pi 兼容 |
| `/clear` | 清空当前 session 消息（保留 config） | cc |
| `/compact` | 手动触发 compact | cc |
| `/config <key> [value]` | 查看/修改配置 | alfred |
| `/debug` | dump 运行时状态 | metacodes §7 |
| `/tasks` | 显示任务列表 | alfred |
| `/plan` | 进入计划模式 | cc |
| `/exit` | 退出 | 通用 |
| `/quit` | 退出（别名） | 通用 |
| `/dump-prompt` | 导出当前 system prompt | cc |
| `/fork` | fork 当前 session（新 branch） | pi §4 |
| `/session <id>` | 切换 session | pi §4 |
| `/sessions` | 列出所有 session | pi §4 |
| `/skill <name> [args]` | 调用 skill | cc |
| `/skills` | 列出可用 skill | cc |
| `/permissions` | 显示当前权限规则 | alfred |
| `/cost` | 显示当前 session 成本 | metacodes |

#### Headless 模式

```rust
// alfred-cli/src/headless.rs
pub async fn run_headless(opts: HeadlessOpts) -> Result<(), CliError> {
    let engine = DefaultConfigEngine::load(&opts.config_dir, opts.cli_overrides)?;
    let provider = AnthropicProvider::new(&engine);
    let store = SqliteSessionStore::new(&opts.data_dir);
    let router = ModelRouter::from_catalog(&engine);
    let caps = build_caps(&engine, &store, &provider);
    let sess = create_session(&caps, &opts);

    let ui = HeadlessUiSink::new();  // emit → stdout, interact → 预置规则
    let stream = AgentLoop::run(sess, provider, tools, caps, ui, router, opts.loop_opts);

    while let Some(event) = stream.next().await {
        match event? {
            AgentEvent::MessageDelta { text } => print!("{text}"),
            AgentEvent::Done { .. } => break,
            AgentEvent::Error { message, .. } => eprintln!("Error: {message}"),
            _ => {}
        }
    }
    Ok(())
}
```

- `HeadlessUiSink::interact` 不弹面板，走 config permission 规则（deny-first）。
- 输出到 stdout，日志/错误到 stderr。
- `--json` flag：输出 NDJSON 事件流（供管道消费）。

---

## 4. 时序图 + 状态转换图

### 4.1 单轮 Agent Loop 时序图

```
用户          AgentLoop         Provider        ToolRegistry      PermissionEngine    UiSink
  │               │                 │                 │                  │               │
  │── prompt ────▶│                 │                 │                  │               │
  │               │                 │                 │                  │               │
  │               │ [continue 1] inter-turn gap       │                  │               │
  │               │ drain steer_queue                  │                  │               │
  │               │ apply pending_tool_updates ──────▶│                  │               │
  │               │◀─────────────────────────────────│                  │               │
  │               │                 │                 │                  │               │
  │               │ build_request    │                 │                  │               │
  │               │ (memory recall,  │                 │                  │               │
  │               │  task frontier,  │                 │                  │               │
  │               │  prompt registry)│                 │                  │               │
  │               │                 │                 │                  │               │
  │               │── stream(req) ─▶│                 │                  │               │
  │               │                 │                 │                  │               │
  │◀── MessageDelta ───────────────│                 │                  │               │
  │   (streaming)  │                 │                 │                  │               │
  │               │                 │                 │                  │               │
  │               │◀── ToolUseComplete ──────────────│                  │               │
  │               │                 │                 │                  │               │
  │               │ [熔断1/2] check                    │                  │               │
  │               │── check ──────────────────────────────────────────▶│               │
  │               │◀──────────────── Ask ─────────────────────────────│               │
  │               │── interact(PermissionAsk) ─────────────────────────────────────────▶│
  │◀── UiPending { PermissionAsk } ────────────────────────────────────────────────────│
  │── POST /respond ─▶│◀──────────── PermissionResponse { AllowOnce } ────────────────│
  │               │                 │                 │                  │               │
  │               │── call ─────────────────────────▶│                  │               │
  │◀── ToolCall ──│                 │                 │                  │               │
  │               │◀── ToolResult ──────────────────│                  │               │
  │◀── ToolResult ─│                 │                 │                  │               │
  │               │                 │                 │                  │               │
  │               │ Session.append   │                 │                  │               │
  │               │ [continue 6] → [continue 1]       │                  │               │
  │               │                 │                 │                  │               │
  │               │── stream(req) ─▶│ (next turn)     │                  │               │
  │               │                 │                 │                  │               │
  │               │◀── EndTurn ──────────────────────│                  │               │
  │               │ [on_stop hook]   │                 │                  │               │
  │               │ [acceptance?]    │                 │                  │               │
  │               │── verify ───────────────────────────────────────────▶│               │
  │               │◀── Pass ────────────────────────────────────────────│               │
  │◀── Done ──────│                 │                 │                  │               │
  │               │ [post-run] drain follow_up         │                  │               │
  │               │                 │                 │                  │               │
```

### 4.2 Plan 模式状态转换图

```
┌─────────┐  EnterPlanMode tool  ┌──────────┐  model outputs <proposed_plan>  ┌───────────────┐
│  Idle   │─────────────────────▶│ Planning │────────────────────────────────▶│ PlanExtracted │
└─────────┘                      └──────────┘                                  └───────────────┘
                                      ▲                                              │
                                      │ Reject                                       │
                                      │                                              ▼
                                      │                                     ┌────────────┐
                                      │                                     │  Approval  │
                                      │                                     └────────────┘
                                      │                                    /      │      \
                                      │                           Accept /       │       \ Reject
                                      │                                 /        │        \
                                      │                        ┌──────────┐    │    ┌──────────┐
                                      │                        │PlanCommit│    │    │  Edit    │
                                      │                        │ (KG DAG) │    │    └──────────┘
                                      │                        └──────────┘    │         │
                                      │                              │         │    re-extract
                                      │                              ▼         │
                                      │                        ┌──────────┐    │
                                      │                        │Executing │    │
                                      │                        └──────────┘    │
                                      │                              │         │
                                      │                              ▼         │
                                      │                        ┌──────────────┐│
                                      │         PlanComplete   │PlanComplete ││
                                      └────────────────────────│             ││
                                                               └──────────────┘│
```

### 4.3 Compact 投影式数据流

```
Conversation (compact 前)
├── [0] User: "实现认证"           ← boundary=0
├── [1] Assistant: "我来..." 
├── [2] ToolUse: Read("auth.rs")
├── [3] ToolResult: "..."
├── [4] Assistant: "发现..."
├── [5] ToolUse: Edit(...)
├── [6] ToolResult: "ok"
├── [7] Assistant: "完成"
└── [8] User: "加测试"

  ↓ compactWithSummary

Conversation (compact 后) — 原始不删，boundary 推进
├── [0] User: "实现认证"           ← boundary=5（推进到此处）
├── [1] Assistant: "（已压缩）"
├── [2] ToolUse: "（已压缩）"
├── [3] ToolResult: "（已压缩）"
├── [4] Assistant: "（已压缩）"
├── [5] System: "摘要：用户要求实现认证，已读取 auth.rs，编辑完成..."  ← summary 插入
├── [6] ToolResult: "ok"           ← task_anchor（不可压缩）
├── [7] Assistant: "完成"
└── [8] User: "加测试"

render_for_provider() 返回:
  [summary(5), ToolResult(6), Assistant(7), User(8)]  ← boundary 之后
```

### 4.4 追加需求注入时序

```
用户          AgentLoop         Tool(subagent)     Provider
  │               │                 │                 │
  │               │── stream ──────────────────────▶│
  │               │                 │                 │
  │── steer ─────▶│ (steer_queue)  │                 │
  │   (排队)      │                 │                 │
  │               │                 │                 │
  │               │◀── ToolUse ─────────────────────│
  │               │── call ────────▶│                 │
  │               │                 │ (执行中)        │
  │               │                 │                 │
  │               │◀── ToolResult ──│                 │
  │               │ Session.append  │                 │
  │               │                 │                 │
  │               │ ===== INTER-TURN GAP =====        │
  │               │ drain steer_queue                 │
  │               │ Session.append(User(steer_text))  │
  │◀── SteerInjected ──│             │                 │
  │               │                 │                 │
  │               │── stream ──────────────────────▶│
  │               │   (含追加 user message)           │
  │◀── MessageDelta ────────────────────────────────│
```

### 4.5 军团编排时序

```
用户     GoalCommander     OfficerAgent     SoldierAgent(×N)    VerificationAgent
  │           │                 │                 │                   │
  │── spec ──▶│                 │                 │                   │
  │           │ decompose       │                 │                   │
  │           │ task_commit_dag │                 │                   │
  │           │── dispatch ────▶│                 │                   │
  │           │                 │ task_frontier   │                   │
  │           │                 │── spawn ───────▶│                   │
  │           │                 │                 │ AgentLoop::run    │
  │◀──────────┤─────────────────┤── progress ────│                   │
  │  (SSE)    │                 │                 │                   │
  │           │                 │◀── Done ────────│                   │
  │           │                 │ task_update     │                   │
  │           │                 │── spawn next ──▶│                   │
  │           │                 │   ...           │                   │
  │           │                 │◀── all Done ────│                   │
  │           │◀── complete ────│                 │                   │
  │           │── verify ────────────────────────────────────────────▶│
  │           │◀── Pass ─────────────────────────────────────────────│
  │◀── Done ──│                 │                 │                   │
  │  (evidence)│                │                 │                   │
```

### 4.6 错误恢复状态转换

```
                    ┌──────────────┐
                    │ provider.stream │
                    └──────┬───────┘
                           │
                    ┌──────▼───────┐
                    │  error class  │
                    └──┬───┬───┬───┘
                       │   │   │
          ┌────────────┘   │   └───────────┐
          ▼                ▼               ▼
   ┌──────────┐    ┌────────────┐   ┌────────────┐
   │Retryable │    │ContextOverflow│  │FallbackModel│
   │(5xx/429) │    └──────┬─────┘   └──────┬─────┘
   └────┬─────┘           │                │
        │                 ▼                ▼
   backoff+jitter    ┌─────────┐     ┌──────────┐
   max 10 retries    │microCompact│   │529×3 →   │
        │            └────┬────┘     │切 model  │
        ▼                 │ retry    └────┬─────┘
   ┌──────────┐           │               │ retry
   │ retry or │     ┌─────▼─────┐         │
   │ surface  │◀────│compactWith│         │
   │  error   │     │Summary    │         │
   └──────────┘     └─────┬─────┘         │
                    ┌─────▼─────┐         │
                    │逐步删老   │         │
                    └─────┬─────┘         │
                    ┌─────▼─────┐         │
                    │reactive   │         │
                    │Compact    │         │
                    └─────┬─────┘         │
                    ┌─────▼─────┐         │
                    │surface    │◀────────┘
                    │error      │
                    └───────────┘
```

### 4.7 会话 Suspend/Resume 状态转换

```
┌────────┐  permission ask   ┌───────────┐  process exit  ┌──────────┐
│Running │─────────────────▶│Suspended  │──────────────▶│Persisted │
└────────┘                   │(suspend.json)│             └──────────┘
     ▲                       └───────────┘                     │
     │                               │                         │ resumeRun
     │                               │ Ctrl+B resume           │
     │                               ▼                         │
     │                       ┌───────────┐                     │
     │                       │Resuming   │◀────────────────────┘
     │                       │(load+inject)│
     │                       └─────┬─────┘
     │                             │
     │    ┌────────────────────────┼────────────────┐
     │    │                        │                │
     │    ▼                        ▼                ▼
     │ ┌──────────┐     ┌──────────────┐    ┌──────────────┐
     │ │Permission│     │ToolInterrupt │    │ In-Stream    │
     │ │Resume    │     │Resume        │    │ Resume       │
     │ │(inject   │     │(inject Error │    │(discard partial│
     │ │ decision)│     │ result)      │    │ + re-stream)  │
     │ └────┬─────┘     └──────┬───────┘    └──────┬───────┘
     │      │                  │                   │
     └──────┴──────────────────┴───────────────────┘
                      │
                      ▼
                ┌──────────┐
                │ Running  │
                └──────────┘
```

### 4.8 `/continue` 中断恢复流程图

```
用户输入 /continue [session_id?]
  │
  ├─ 解析 session_id（无参数→当前/最近 session）
  ▼
┌─────────────────────────────────────────────────┐
│ load_session_for_continue                       │
│  ├─ suspend.json 存在?                           │
│  │   ├─ Y → 加载 SuspendInfo → resumeRun 流程   │
│  │   └─ N → 从 SessionStore 加载完整 session     │
│  ├─ detect_interruption_point(session)           │
│  │   ├─ InStreamInterrupt                       │
│  │   ├─ PendingToolUse                          │
│  │   ├─ SuspendedResume                         │
│  │   ├─ FollowUpResume                          │
│  │   └─ NoInterruption → 提示用户，退出          │
│  └─ 事务性验证（临时副本试加载）                   │
└───────────────────────┬─────────────────────────┘
                        │
          ┌─────────────┼─────────────┐
          ▼             ▼             ▼
   ┌────────────┐ ┌──────────┐ ┌────────────┐
   │InStream    │ │PendingTool│ │Suspended   │
   │Interrupt   │ │Use       │ │Resume      │
   │            │ │          │ │            │
   │丢弃 partial│ │注入 Error│ │走 §19.1    │
   │assistant   │ │ToolResult│ │分场景恢复  │
   │+ 注入续跑  │ │+ 注入续跑│ │            │
   │指令        │ │指令      │ │            │
   └─────┬──────┘ └────┬─────┘ └─────┬──────┘
         │              │             │
         └──────────────┴─────────────┘
                        │
                        ▼
              ┌──────────────────┐
              │ AgentLoop::run   │
              │ (resumed session)│
              │                  │
              │ budget 继承:     │
              │  task_budget ✓   │
              │  cost_budget ✓   │
              │  max_iterations  │
              │   (重置)         │
              └──────────────────┘
                        │
                        ▼
              ┌──────────────────┐
              │ yield            │
              │ continue_resumed │
              │ {interruption_   │
              │  point}          │
              └──────────────────┘
```

---

## 5. 测试策略 + 验收用例

### 5.1 测试分层

| 层级 | 范围 | 工具 | 运行时机 |
|---|---|---|---|
| 单元测试 | 单个 crate 内的 struct/fn/逻辑 | `cargo test -p <crate>` | 每次 commit |
| 集成测试 | 跨 crate 协作（mock provider + real loop） | `cargo test --test <name>` | 每次 commit |
| E2E 测试 | 完整 server/CLI（cassette 回放） | `cargo test --test e2e` | PR merge 前 |
| 属性测试 | 状态机不变量（compact 不丢原始、熔断阈值） | `proptest` crate | 每次 commit |

### 5.2 各 crate 测试矩阵

#### alfred-proto
| 用例 | 验证点 |
|---|---|
| `test_message_serde_roundtrip` | Message → JSON → Message 相等 |
| `test_message_bincode_roundtrip` | Message → bincode → Message 相等 |
| `test_agent_event_all_variants` | 18 变体序列化/反序列化 |
| `test_ui_request_response_serde` | 6 种 UiRequest/UiResponse 面板序列化 |
| `test_model_desc_serde` | ModelDesc + ThinkingSpec 序列化 |
| `test_error_kind_hierarchy` | ErrorKind 嵌套 enum 序列化 |

#### alfred-config
| 用例 | 验证点 |
|---|---|
| `test_6_layer_merge_priority` | 6 层来源按优先级覆盖 |
| `test_sensitive_field_trusted_only` | sensitive 字段只从 trusted 取 |
| `test_deny_first_merge` | 任一层 deny 即 deny |
| `test_array_concat_priority` | 数组按优先级拼接 |
| `test_env_registry_completeness` | ENV_REGISTRY 覆盖所有 `ALFRED_*` |
| `test_migration_chain` | v1→v2→v3 迁移正确 |
| `test_hot_reload` | 文件变更触发 watch 回调 |
| `test_internal_write_no_loop` | internal_writes 防回环 |

#### alfred-core
| 用例 | 验证点 |
|---|---|
| `test_single_turn_loop_mock` | mock provider + mock tool 单轮 Done |
| `test_tool_use_continuation` | tool_use → 下一轮 → Done |
| `test_zero_gain_tracker` | 重复 Read 同 offset 3 次 → 熔断 |
| `test_same_tool_error_tracker` | 同工具同错 3 次 → 熔断 |
| `test_cost_budget_guard` | 累计成本超限 → 熔断 |
| `test_max_iterations` | 迭代上限 → 熔断 |
| `test_steer_injection_inter_turn` | steer 在 inter-turn gap 注入 |
| `test_interrupt_in_stream` | interrupt 中断 stream + partial 保留 |
| `test_followup_post_run` | Done 后 followUp 续跑 |
| `test_tool_updates_delayed_apply` | tool_updates 延迟到 inter-turn gap |
| `test_acceptance_gate_pass` | verification Pass → Done |
| `test_acceptance_gate_fail` | verification Fail → inject feedback → continue |
| `test_no_infra_dependency` | `Cargo.toml` 无 infra 依赖（编译验证） |
| `test_model_router_explicit` | opts.model 显式指定优先级最高 |
| `test_model_router_task_category` | task_routing 按类别选 model |
| `test_model_router_complexity` | complexity_routing 启发式评估选 model |
| `test_thinking_level_clamp` | 请求 High 但 model 只支持 Medium → 钳制 |
| `test_thinking_format_anthropic` | AnthropicReasoningEffort 格式解析 |
| `test_thinking_format_openai` | OpenAiReasoning 格式解析 |
| `test_model_switch_compact` | 大窗→小窗切换触发旧模型 compact |
| `test_model_alias_resolution` | "sonnet" → 完整 model id |
| `test_subagent_model_inherit` | SubagentModelPolicy::Inherit 继承父 |
| `test_subagent_model_specified` | subagent 用独立 model |

#### alfred-permission
| 用例 | 验证点 |
|---|---|
| `test_deny_first_semantics` | deny 规则优先 |
| `test_protected_paths_always_ask` | protected paths 永远 ask |
| `test_always_allow_persisted` | AlwaysAllow 写入 store 后复用 |
| `test_glob_pattern_matching` | glob 模式匹配路径/命令 |
| `test_tool_level_check_permission` | tool 级钩子覆盖规则 |

#### alfred-sandbox
| 用例 | 验证点 |
|---|---|
| `test_realpath_symlink_traversal` | 软链穿越被拒 |
| `test_deny_write_priority` | denyWrite 覆盖 allow |
| `test_bash_ast_dangerous_patterns` | `rm -rf /` 被拒 |
| `test_find_exec_no_false_positive` | `find -exec \;` 不误报 |
| `test_unescape_bypass` | 转义绕过被修复 |
| `test_network_domain_match` | allowedDomains 匹配/拒绝 |

#### alfred-memory
| 用例 | 验证点 |
|---|---|
| `test_kg_scoped_recall_min_score` | 低于 min_score 的结果被过滤 |
| `test_kg_scoped_recall_decay` | 相对衰减排序 |
| `test_compact_projection_no_delete` | compact 后原始消息数量不变 |
| `test_compact_task_anchor_preserved` | 任务锚消息不被压缩 |
| `test_auto_mem_upsert_stable` | ID-based upsert 不留旧版本 |
| `test_task_dag_frontier` | 依赖完成后 frontier 正确更新 |
| `test_task_dag_auto_unlock` | 依赖闭合后 auto-unlock |
| `test_memory_extractor_mock` | mock forked agent 蒸馏记忆 |
| `test_export_docs` | KG → markdown 导出 |

#### alfred-perception
| 用例 | 验证点 |
|---|---|
| `test_symbols_query` | 符号查询返回正确 |
| `test_diagnostics` | 诊断返回正确 |
| `test_lsp_warming_status` | 冷启动标记 Warming |
| `test_dep_graph_incremental` | 文件变更后增量更新 |
| `test_call_graph_synthesis` | LSP + AST 合成调用图 |

#### alfred-verification
| 用例 | 验证点 |
|---|---|
| `test_test_check_pass` | cargo test 0 退出码 → Pass |
| `test_test_check_fail_veto` | cargo test 非 0 → Fail（deterministic veto） |
| `test_judge_non_veto` | judge Fail 但硬门 Pass → 仍 Pass |
| `test_verification_agent_verdict` | VERDICT: PASS/FAIL 解析 |

#### alfred-infra
| 用例 | 验证点 |
|---|---|
| `test_anthropic_sse_parse` | mock SSE → StreamChunk 正确 |
| `test_provider_credential_per_call` | 多租户 credential 切换 |
| `test_model_to_provider_resolve` | model 字符串 → provider 路由 |
| `test_fallback_model_switch` | 529×3 → fallback model |
| `test_streaming_to_non_streaming` | streaming 失败 → non-streaming |
| `test_sqlite_session_persist` | save → load → 数据一致 |
| `test_mcp_stdio_connect` | mock MCP server stdio 连接 |
| `test_net_client_h3_prefer` | HTTP/3 可用时优先使用 |
| `test_net_client_h3_fallback_h2` | HTTP/3 不可用 → 降级 HTTP/2 |
| `test_net_client_h2_fallback_h1` | HTTP/2 不可用 → 降级 HTTP/1.1 |
| `test_scheduler_concurrency_limit` | 全局并发超限 → 等待 |
| `test_scheduler_per_host_limit` | per-host 并发超限 → 等待 |
| `test_scheduler_rate_limit` | RPS 超限 → 限流 |
| `test_scheduler_priority_queue` | 高优先级请求插队 |
| `test_scheduler_backoff_429` | 429 → 指数退避 |
| `test_scheduler_circuit_breaker` | 连续失败 5 次 → 熔断 60s |

#### alfred-tools
| 用例 | 验证点 |
|---|---|
| `test_read_tool` | Read 返回文件内容 |
| `test_bash_tool_permission` | Bash 走 permission check |
| `test_large_result_persist` | 超限结果落盘 + 摘要返回 |
| `test_agent_tool_subagent` | Agent 工具 spawn subagent |
| `test_plan_gate_lifecycle` | EnterPlanMode → propose → approve → commit DAG |

#### alfred-swarm
| 用例 | 验证点 |
|---|---|
| `test_hierarchical_swarm` | GoalCommander → Officer → Soldier |
| `test_permission_bridge` | soldier 权限转发 officer |
| `test_lease_renewal` | 心跳续租约 |
| `test_shared_battlefield_message` | SharedMessage from 框架设置 |

#### alfred-server
| 用例 | 验证点 |
|---|---|
| `test_create_session_sse` | POST /sessions → POST /messages → SSE 流 |
| `test_permission_respond` | SSE permission_required → POST /respond → 继续 |
| `test_steer_api` | POST /steer → SteerInjected event |
| `test_multi_tenant_isolation` | tenant A 不可见 tenant B session |
| `test_ui_sink_timeout` | 超时 → suspend / deny |
| `test_ui_permission_ask_panel` | PermissionAsk SSE → POST /respond → 继续 |
| `test_ui_user_question_panel` | UserQuestion SSE → 多选回答 → 继续 |
| `test_ui_plan_approval_panel` | PlanApproval SSE → Approve → commit DAG |
| `test_ui_verification_prompt_panel` | VerificationPrompt SSE → Accept → Done |
| `test_ui_file_editor_panel` | FileEditor SSE → 编辑返回 → 继续 |
| `test_ui_custom_panel` | Custom SSE → 自定义响应 → 继续 |
| `test_ui_cancelled_disconnect` | SSE 断连 → Cancelled(Disconnected) → suspend |
| `test_goal_api` | POST /goals → GET /events → Done |
| `test_continue_api` | POST /continue → 检测中断点 → 续跑 |
| `test_continue_in_stream_interrupt` | streaming 中断后 continue 续跑 |
| `test_continue_pending_tool_use` | tool_use 无 result → continue 注入 Error result |
| `test_continue_cross_process` | 进程退出后 `--continue <id>` 跨进程恢复 |

### 5.3 Mock 策略

| 组件 | Mock 方式 |
|---|---|
| Provider | `MockProvider` 实现 `Provider` trait，返回预设 `StreamChunk` 序列 |
| Tool | `MockTool` 实现 `Tool` trait，返回预设 `ToolResult` |
| UiSink | `MockUiSink` 实现 `UiSink`，预置 `UiResponse` 队列（按 panel kind 路由） |
| Shell | `MockShell` 返回预设 `ShellOutput` |
| FileSystem | `MockFs` 内存 HashMap<PathBuf, Vec<u8>> |
| LSP | `MockPerception` 返回预设符号/诊断 |
| forked agent | `MockForkedAgent` 返回预设摘要/记忆（用于 compact/蒸馏测试） |

### 5.4 E2E 测试（cassette 回放）

```rust
// tests/e2e/headless.rs
#[tokio::test]
async fn test_headless_single_prompt() {
    let cassette = load_cassette("tests/cassettes/simple_qa.json");
    let provider = MockProvider::from_cassette(cassette);
    let store = InMemorySessionStore::new();
    let (caps, router) = build_test_caps(provider, store);
    let sess = create_session(&caps);
    let stream = AgentLoop::run(sess, caps, ui, router, opts);
    let events = collect_all(stream).await;
    assert!(events.last().is_done());
}
```

### 5.5 属性测试（proptest）

```rust
proptest! {
    #[test]
    fn compact_never_deletes_original(
        messages in prop::vec(message_strategy(), 1..100),
        anchor_count in 0..10u32,
    ) {
        let mut conv = Conversation::from_messages(messages);
        let original_len = conv.messages.len();
        compact(&mut conv, anchors).unwrap();
        prop_assert_eq!(conv.messages.len(), original_len + 1); // +summary
        prop_assert!(conv.boundary < conv.messages.len());
    }

    #[test]
    fn merge_priority_higher_wins(
        values in prop::vec(config_value_strategy(), 1..6),  // 6 层配置来源
    ) {
        let merged = merge_by_priority(values);
        prop_assert_eq!(merged, values.last().unwrap().value);
    }
}
```

### 5.6 CI 流水线

```yaml
# .github/workflows/ci.yml
jobs:
  test:
    strategy:
      matrix:
        crate: [proto, config, core, permission, sandbox, memory, perception, verification, infra, tools, extensions, swarm, server, cli, sdk]
    steps:
      - cargo test -p alfred-{crate}
  feature_matrix:
    strategy:
      matrix:
        features: [default, anthropic, openai, sqlite-session, mcp, h3, grpc, vector, minimal]
    steps:
      - cargo test --no-default-features --features {features}
  msrv:
    steps:
      - rustup install 1.85
      - cargo +1.85 test
  lint:
    steps:
      - cargo clippy --workspace -- -D warnings
      - cargo fmt --check
  dep_check:
    steps:
      - cargo deny check  # 许可证/安全审计
      # 铁律验证：alfred-core 不依赖 infra
      - cargo tree -p alfred-core | grep -q "alfred-infra" && exit 1 || exit 0
```

---

*本文档为 alfred 技术方案设计，对应 `ARCHITECTURE.md` 架构设计，覆盖 Cargo.toml/feature 矩阵/核心实现/时序图/测试策略，可直接进入编码阶段。*