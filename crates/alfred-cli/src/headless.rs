//! Headless mode — run prompt without TUI
//!
//! parse args -> build engine -> run -> output

use anyhow::Result;
use async_trait::async_trait;
use tracing::info;

use alfred_core::{Capabilities, UiSink};
use alfred_proto::AgentEvent;

use crate::cli::CliArgs;

/// Run headless mode
pub async fn run_headless(args: &CliArgs) -> Result<()> {
    let prompt = args.prompt.as_ref()
        .ok_or_else(|| anyhow::anyhow!("headless mode requires --prompt"))?;

    // 从 ~/.alfred/config.toml 加载本地 LLM 配置
    let llm_config = load_llm_config();
    let default_model = llm_config.as_ref().map(|c| c.model.clone()).unwrap_or_else(|| "sonnet".to_string());

    let model = args.model.as_ref()
        .map(|s| s.as_str())
        .unwrap_or(&default_model);

    info!("headless mode: model={}, prompt={}", model, prompt);

    // parse slash command
    if let Some(cmd) = crate::slash::parse_slash_command(prompt) {
        let output = crate::slash::execute_slash_command(&cmd);
        println!("{}", output);
        return Ok(());
    }

    // build AgentLoop + Capabilities and execute
    use std::sync::Arc;
    use parking_lot::RwLock;
    use alfred_core::{
        AgentLoop, Conversation, LoopOptions, ModelCatalog,
        ModelRouter, PromptRegistry, Session, SessionMode, ToolRegistry,
        injection, register_default_sections,
    };
    use alfred_proto::{
        ContentBlock, Message, Role, SessionConfig, SessionId,
        Usage, RouterConfig, ComplexityRouting, ComplexityAssessor,
        SubagentModelPolicy, ThinkingSpec, ThinkingFormat, ThinkingLevel,
        ThinkingLevelMap, ModelDesc, ModelTier, ModelCaps, Pricing,
    };
    use tokio_util::sync::CancellationToken;

    // provider — 从配置文件构造，或 fallback 到环境变量
    let provider: Arc<dyn alfred_core::Provider> = match &llm_config {
        Some(cfg) => {
            let p = if cfg.auth_mode == "bearer" {
                alfred_infra::AnthropicProvider::with_bearer_auth(&cfg.base_url)
            } else {
                alfred_infra::AnthropicProvider::with_base_url(&cfg.base_url)
            };
            let p = if let Some(ref pid) = cfg.profile_id { p.with_profile_id(pid) } else { p };
            Arc::new(p)
        }
        None => Arc::new(
            alfred_infra::AnthropicProvider::from_env()
                .unwrap_or_else(|| alfred_infra::AnthropicProvider::new())
        ),
    };

    // LoopOptions — 注入 credential
    let mut opts = LoopOptions::with_defaults();
    if let Some(ref cfg) = llm_config {
        opts.model = Some(cfg.model.clone());
        opts.credential = load_token(cfg)
            .map(|token| alfred_proto::Credential::OAuth { token, refresh_token: None })
            .unwrap_or(alfred_proto::Credential::None);
    }

    // tool registry — 注册全部内置工具
    let tools = Arc::new(ToolRegistry::new());
    {
        use alfred_tools::*;
        tools.register("Read", Arc::new(ReadTool::new()));
        tools.register("Write", Arc::new(WriteTool::new()));
        tools.register("Edit", Arc::new(EditTool::new()));
        tools.register("Glob", Arc::new(GlobTool::new()));
        tools.register("Grep", Arc::new(GrepTool::new()));
        tools.register("Bash", Arc::new(BashTool::new()));
        tools.register("Task", Arc::new(TaskTool::new()));
        tools.register("MemoryStore", Arc::new(MemoryStoreTool::new()));
        tools.register("AskUser", Arc::new(AskUserTool::new()));
        tools.register("WebSearch", Arc::new(WebSearchTool::new()));
        tools.register("WebFetch", Arc::new(WebFetchTool::new()));
        tools.register("Skill", Arc::new(SkillTool::new()));
        tools.register("PlanGate", Arc::new(PlanGateTool::new()));
    }

    // prompt registry — 注册内置 section
    let prompts = Arc::new({
        let reg = PromptRegistry::new();
        register_default_sections(&reg);
        reg
    });

    // model catalog
    let catalog = Arc::new(ModelCatalog::new());
    catalog.register(ModelDesc {
        id: model.to_string(), provider: "anthropic".to_string(),
        display_name: model.to_string(), tier: ModelTier::Standard,
        context_window: 200000, max_output_tokens: 16384,
        pricing: Pricing { input_per_mtok: 0.0, output_per_mtok: 0.0, cache_write_per_mtok: 0.0, cache_read_per_mtok: 0.0 },
        caps: ModelCaps { supports_vision: false, supports_tool_use: true, supports_cache_control: false, supports_parallel_tool_use: false, supports_thinking: false, supports_json_mode: false },
        thinking: ThinkingSpec { format: ThinkingFormat::None, level_map: ThinkingLevelMap::default(), default_level: ThinkingLevel::Off },
        aliases: vec![],
    });
    let router = Arc::new(ModelRouter::new(catalog, RouterConfig {
        default_model: model.to_string(),
        fallback_model: None,
        task_routing: std::collections::HashMap::new(),
        complexity_routing: ComplexityRouting { enabled: false, assessor: ComplexityAssessor::Heuristic, rules: vec![] },
        subagent_model: SubagentModelPolicy::Inherit,
    }));

    // AgentTool — 注册带依赖的版本（可实际 spawn 子 agent）
    {
        use alfred_tools::AgentTool;
        let agent_tool = AgentTool::new_with_deps(
            provider.clone(),
            router.clone(),
            prompts.clone(),
            tools.clone(),
        );
        tools.register("Agent", Arc::new(agent_tool));
    }

    // channels for injection (tx 端保留供未来 steer/followup 使用)
    let (steer_tx, steer_rx) = tokio::sync::mpsc::channel::<injection::SteerRequest>(16);
    let (fu_tx, fu_rx) = tokio::sync::mpsc::channel(16);
    let (nt_tx, nt_rx) = tokio::sync::mpsc::channel(16);
    let cancel = CancellationToken::new();
    let _ = (steer_tx, fu_tx, nt_tx); // 抑制 unused 警告

    let sess = Arc::new(RwLock::new(Session {
        id: SessionId::new(),
        conversation: Conversation {
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentBlock::Text(prompt.clone())],
                interrupted: false,
                metadata: None,
            }],
            boundary: 0,
            task_anchors: std::collections::HashSet::new(),
        },
        config: SessionConfig {
            model: None, fallback_model: None, thinking_level: None,
            max_iterations: 50, max_continuations: 5, cost_budget_usd: None,
            acceptance_spec: None,
        },
        usage: Usage::zero(),
        permission_rules: vec![],
        active_tools: std::collections::HashSet::new(),
        task_dag_id: None,
        goal_ref: None,
        mode: SessionMode::Normal,
        injection: injection::InjectionChannels {
            steer: steer_rx,
            interrupt: cancel.clone(),
            follow_up: fu_rx,
            next_turn: nt_rx,
            mode: injection::QueueMode::All,
            steer_propagation: injection::SteerPropagation::None,
        },
        boundary: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }));

    // caps
    let caps = build_headless_caps(
        tokio::sync::mpsc::channel(1).1, // steer_rx already moved to session
        tokio::sync::mpsc::channel(1).1, // fu_rx already moved to session
        tokio::sync::mpsc::channel(1).1, // nt_rx already moved to session
        cancel,
    );

    // UiSink: print to stdout
    let ui: Arc<dyn UiSink> = Arc::new(StdoutUiSink);

    // run AgentLoop with prompts
    let mut stream = AgentLoop::run_with_prompts(
        sess, provider, tools, caps, ui, router,
        opts, prompts,
    );

    use tokio_stream::StreamExt;
    while let Some(result) = stream.next().await {
        match result {
            Ok(envelope) => {
                if let AgentEvent::MessageDelta { text } = envelope.payload {
                    print!("{}", text);
                }
            }
            Err(e) => {
                eprintln!("error: {:?}", e);
                break;
            }
        }
    }
    println!();

    Ok(())
}

/// StdoutUiSink — print events to stdout
struct StdoutUiSink;

#[async_trait]
impl UiSink for StdoutUiSink {
    async fn emit(&self, event: &AgentEvent) {
        match event {
            AgentEvent::MessageDelta { text } => {
                print!("{}", text);
            }
            _ => {}
        }
    }

    async fn interact(&self, req: &alfred_proto::UiRequest) -> alfred_proto::UiResponse {
        match req {
            alfred_proto::UiRequest::PermissionAsk(_) => {
                alfred_proto::UiResponse::Permission(alfred_proto::PermissionResponse {
                    action: alfred_proto::PermissionAction::AllowOnce,
                    remember: false,
                })
            }
            alfred_proto::UiRequest::VerificationPrompt(_) => {
                alfred_proto::UiResponse::Verification(alfred_proto::VerificationResponse {
                    action: alfred_proto::VerificationAction::Accept,
                })
            }
            alfred_proto::UiRequest::PlanApproval(_) => {
                alfred_proto::UiResponse::PlanApproval(alfred_proto::PlanApprovalResponse {
                    action: alfred_proto::PlanAction::Approve,
                    modified_plan: None,
                })
            }
            _ => alfred_proto::UiResponse::Cancelled {
                reason: alfred_proto::CancelReason::UserCancelled,
            },
        }
    }
}

/// Build caps for headless mode — 使用真实实现
pub fn build_headless_caps(
    steer_rx: tokio::sync::mpsc::Receiver<alfred_core::injection::SteerRequest>,
    fu_rx: tokio::sync::mpsc::Receiver<String>,
    nt_rx: tokio::sync::mpsc::Receiver<String>,
    _cancel: tokio_util::sync::CancellationToken,
) -> Capabilities {
    use std::sync::Arc;
    use async_trait::async_trait;
    use tokio_util::sync::CancellationToken;
    use alfred_core::{
        ConfigSource, ExecutionEnv, FileSystem, FsError, FileMetadata,
        SessionHandle, SessionMode,
        Shell, ShellKind, ShellOpts, ShellOutput, ShellError, SessionError,
        injection, MemoryEngine,
        StdioMcpRegistry, NullEventSink,
    };
    use alfred_proto::Message;

    struct LocalFs;
    #[async_trait]
    impl FileSystem for LocalFs {
        async fn read(&self, p: &std::path::Path) -> Result<Vec<u8>, FsError> {
            std::fs::read(p).map_err(|e| FsError::Io(e.to_string()))
        }
        async fn write(&self, p: &std::path::Path, data: &[u8]) -> Result<(), FsError> {
            std::fs::write(p, data).map_err(|e| FsError::Io(e.to_string()))
        }
        async fn list(&self, d: &std::path::Path, _pat: &str) -> Result<Vec<std::path::PathBuf>, FsError> {
            let mut result = vec![];
            if let Ok(entries) = std::fs::read_dir(d) {
                for entry in entries.flatten() {
                    result.push(entry.path());
                }
            }
            Ok(result)
        }
        async fn exists(&self, p: &std::path::Path) -> bool { p.exists() }
        async fn metadata(&self, p: &std::path::Path) -> Result<FileMetadata, FsError> {
            let m = std::fs::metadata(p).map_err(|e| FsError::Io(e.to_string()))?;
            Ok(FileMetadata {
                size: m.len(),
                is_dir: m.is_dir(),
                is_read_only: m.permissions().readonly(),
                modified: m.modified().ok().map(|t| chrono::DateTime::<chrono::Utc>::from(t)),
            })
        }
    }

    struct LocalShell;
    #[async_trait]
    impl Shell for LocalShell {
        async fn execute(&self, cmd: &alfred_core::CommandSpec, opts: &ShellOpts) -> Result<ShellOutput, ShellError> {
            let start = std::time::Instant::now();
            let program = &cmd.program;
            let args: Vec<&str> = cmd.args.iter().map(|s| s.as_str()).collect();

            let mut command = if cfg!(windows) {
                let mut c = tokio::process::Command::new("cmd");
                c.arg("/C").arg(program).args(&args);
                c
            } else {
                let mut c = tokio::process::Command::new(program);
                c.args(&args);
                c
            };
            if let Some(cwd) = &opts.cwd {
                command.current_dir(cwd);
            }

            let output = command.output().await
                .map_err(|e| ShellError::ExecutionFailed(format!("{}: {}", program, e)))?;

            Ok(ShellOutput {
                stdout: String::from_utf8_lossy(&output.stdout).to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).to_string(),
                exit_code: output.status.code().unwrap_or(-1),
                duration_ms: start.elapsed().as_millis() as u64,
            })
        }
        fn supported_shells(&self) -> &[ShellKind] { &[ShellKind::Bash] }
    }

    struct LocalExecEnv;
    impl ExecutionEnv for LocalExecEnv {
        fn cwd(&self) -> &std::path::Path { std::path::Path::new(".") }
        fn env_vars(&self) -> &std::collections::HashMap<String, String> {
            static EMPTY: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
            EMPTY.get_or_init(std::collections::HashMap::new)
        }
        fn platform(&self) -> alfred_core::Platform {
            if cfg!(windows) { alfred_core::Platform::Windows }
            else if cfg!(target_os = "macos") { alfred_core::Platform::MacOS }
            else { alfred_core::Platform::Linux }
        }
    }

    /// In-memory session handle — 真实存储消息，支持多轮对话
    struct InMemorySess {
        id: alfred_proto::SessionId,
        messages: parking_lot::RwLock<Vec<Message>>,
        mode: parking_lot::RwLock<SessionMode>,
        injection: alfred_core::injection::InjectionChannels,
    }
    #[async_trait]
    impl SessionHandle for InMemorySess {
        fn id(&self) -> &alfred_proto::SessionId { &self.id }
        async fn append_message(&self, m: Message) -> Result<usize, SessionError> {
            let mut msgs = self.messages.write();
            msgs.push(m);
            Ok(msgs.len())
        }
        async fn active_messages(&self) -> Result<Vec<Message>, SessionError> {
            Ok(self.messages.read().clone())
        }
        async fn estimate_tokens(&self) -> Result<u32, SessionError> {
            let msgs = self.messages.read();
            let chars: usize = msgs.iter().map(|m| {
                m.content.iter().map(|c| match c {
                    alfred_proto::ContentBlock::Text(t) => t.len(),
                    _ => 8,
                }).sum::<usize>()
            }).sum();
            Ok((chars as f64 / 4.0) as u32)
        }
        fn mode(&self) -> SessionMode { self.mode.read().clone() }
        async fn set_mode(&self, m: SessionMode) { *self.mode.write() = m; }
        fn injection(&self) -> &alfred_core::injection::InjectionChannels { &self.injection }
    }

    /// Adapter: bridges alfred_config::DefaultConfigEngine (ConfigEngine trait)
    /// to alfred_core::ConfigSource trait expected by Capabilities::builder.
    struct ConfigEngineAdapter {
        engine: alfred_config::DefaultConfigEngine,
    }
    impl ConfigEngineAdapter {
        fn new(engine: alfred_config::DefaultConfigEngine) -> Self {
            Self { engine }
        }
    }
    impl ConfigSource for ConfigEngineAdapter {
        fn get(&self, key: &str) -> Option<serde_json::Value> {
            let merged = alfred_config::ConfigEngine::raw_merged(&self.engine);
            alfred_config::get_by_path(&merged, key).cloned()
        }
    }

    // D-02 修复：使用 DefaultConfigEngine 加载 ~/.alfred/config.toml 和 .alfred/config.toml
    let config_dir = std::path::Path::new(".").join(".alfred");
    let user_config = alfred_home().join("config.toml");
    let config_engine = match alfred_config::DefaultConfigEngine::load(
        &config_dir,
        Some(&user_config),
        serde_json::Value::Object(serde_json::Map::new()),
    ) {
        Ok(engine) => engine,
        Err(e) => {
            tracing::warn!(error = ?e, "DefaultConfigEngine load failed, using empty config");
            alfred_config::DefaultConfigEngine::from_layers(vec![])
        }
    };

    // D-05 修复：使用 SqliteMemoryEngine 跨重启持久化记忆
    let memory_db = std::path::Path::new(".").join(".alfred").join("alfred_memory.db");
    let memory_engine: Arc<dyn MemoryEngine> =
        match alfred_memory::SqliteMemoryEngine::open(&memory_db) {
            Ok(engine) => Arc::new(engine),
            Err(e) => {
                tracing::warn!(error = ?e, "SqliteMemoryEngine open failed, falling back to InMemory");
                Arc::new(alfred_memory::InMemoryMemoryEngine::new())
            }
        };

    Capabilities::builder(
        Arc::new(LocalFs),
        Arc::new(LocalShell),
        Arc::new(LocalExecEnv),
        Arc::new(InMemorySess {
            id: alfred_proto::SessionId::new(),
            messages: parking_lot::RwLock::new(vec![]),
            mode: parking_lot::RwLock::new(SessionMode::Normal),
            injection: injection::InjectionChannels {
                steer: steer_rx,
                interrupt: CancellationToken::new(),
                follow_up: fu_rx,
                next_turn: nt_rx,
                mode: injection::QueueMode::All,
                steer_propagation: injection::SteerPropagation::None,
            },
        }),
        Arc::new(alfred_permission::DefaultPermissionEngine::new()),
        Arc::new(alfred_sandbox::DefaultSandboxEngine::new(alfred_sandbox::SandboxConfig::default())),
        memory_engine,
        Arc::new(alfred_perception::FileBasedPerceptionEngine::new(".")),
        Arc::new(alfred_verification::DefaultVerificationEngine::new()),
        Arc::new(StdioMcpRegistry::new()),
        Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
        Arc::new(ConfigEngineAdapter::new(config_engine)),
        Arc::new(NullEventSink::new()),
    )
}

// ═══════════════════════════════════════════════════════════════
// 本地 LLM 配置 — 从 ~/.alfred/config.toml 读取
// ═══════════════════════════════════════════════════════════════

#[derive(Debug, Clone, serde::Deserialize)]
pub struct LlmConfig {
    pub base_url: String,
    pub model: String,
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    #[serde(default = "default_token_env")]
    pub token_env: String,
    pub profile_id: Option<String>,
}

fn default_auth_mode() -> String { "bearer".to_string() }
fn default_token_env() -> String { "ALFRED_LLM_TOKEN".to_string() }

#[derive(Debug, serde::Deserialize)]
struct ConfigFile {
    llm: LlmConfig,
}

pub fn alfred_home() -> std::path::PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    std::path::Path::new(&home).join(".alfred")
}

/// 候选配置文件路径（按优先级）
pub fn config_candidates() -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    // 1. 项目 .alfred/config.local.toml（本地调试，gitignore）
    if let Ok(manifest) = std::env::current_exe() {
        // 从 binary 位置向上找 .alfred 目录
        let mut dir = manifest.parent();
        while let Some(d) = dir {
            let candidate = d.join(".alfred");
            if candidate.is_dir() {
                paths.push(candidate.join("config.local.toml"));
                paths.push(candidate.join("config.toml"));
                break;
            }
            dir = d.parent();
        }
    }
    // 2. ~/.alfred/config.toml
    paths.push(alfred_home().join("config.toml"));
    paths
}

pub fn load_llm_config() -> Option<LlmConfig> {
    for path in config_candidates() {
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(config) = toml::from_str::<ConfigFile>(&content) {
                return Some(config.llm);
            }
        }
    }
    None
}

/// 从环境变量或 metacode auth.json 读取 token
pub fn load_token(config: &LlmConfig) -> Option<String> {
    // 1. 环境变量
    if let Ok(v) = std::env::var(&config.token_env) {
        if !v.is_empty() {
            return Some(v);
        }
    }
    // 2. metacode auth.json（本地调试回退）
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    let auth_path = std::path::Path::new(&home).join(".metacode").join("auth.json");
    let content = std::fs::read_to_string(&auth_path).ok()?;
    let auth: serde_json::Value = serde_json::from_str(&content).ok()?;
    let token = auth.get("tokens")
        .and_then(|t| t.get("access_token"))
        .and_then(|v| v.as_str())?
        .to_string();
    if !token.is_empty() { Some(token) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::CliArgs;
    use clap::Parser;

    #[tokio::test]
    async fn test_headless_slash_help() {
        let args = CliArgs::try_parse_from(["alfred", "-p", "/help"]).unwrap();
        let result = run_headless(&args).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_headless_slash_model() {
        let args = CliArgs::try_parse_from(["alfred", "-p", "/model opus"]).unwrap();
        let result = run_headless(&args).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_headless_no_prompt() {
        let args = CliArgs::try_parse_from(["alfred"]).unwrap();
        let result = run_headless(&args).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_headless_regular_prompt() {
        let args = CliArgs::try_parse_from(["alfred", "-p", "hello world"]).unwrap();
        let result = run_headless(&args).await;
        assert!(result.is_ok());
    }
}