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

    let model = args.model.as_ref()
        .map(|s| s.as_str())
        .unwrap_or("sonnet");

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
        ModelRouter, Session, SessionMode, ToolRegistry,
        injection,
    };
    use alfred_proto::{
        ContentBlock, Message, Role, SessionConfig, SessionId,
        Usage, RouterConfig, ComplexityRouting, ComplexityAssessor,
        SubagentModelPolicy, ThinkingSpec, ThinkingFormat, ThinkingLevel,
        ThinkingLevelMap, ModelDesc, ModelTier, ModelCaps, Pricing,
    };
    use tokio_util::sync::CancellationToken;

    // provider (AnthropicProvider or mock)
    let provider: Arc<dyn alfred_core::Provider> = Arc::new(
        alfred_infra::AnthropicProvider::new()
    );

    // tool registry
    let tools = Arc::new(ToolRegistry::new());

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

    // session
    let (_, steer_rx) = tokio::sync::mpsc::channel(16);
    let (_, fu_rx) = tokio::sync::mpsc::channel(16);
    let (_, nt_rx) = tokio::sync::mpsc::channel(16);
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
            interrupt: CancellationToken::new(),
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
    let caps = build_headless_caps();

    // UiSink: print to stdout
    let ui: Arc<dyn UiSink> = Arc::new(StdoutUiSink);

    // run AgentLoop
    let mut stream = AgentLoop::run(sess, provider, tools, caps, ui, router, LoopOptions::with_defaults());

    use tokio_stream::StreamExt;
    while let Some(result) = stream.next().await {
        match result {
            Ok(event) => {
                if let AgentEvent::MessageDelta { text } = event {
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

/// Build minimal caps for headless mode
fn build_headless_caps() -> Capabilities {
    use std::sync::Arc;
    use async_trait::async_trait;
    use alfred_core::{
        ConfigSource, ExecutionEnv, FileSystem, FsError, FileMetadata,
        PermissionEngine, PermissionError, PermissionRequest, PermissionRule,
        SandboxEngine, SandboxProfile, SandboxError, SessionHandle, SessionMode,
        Shell, ShellKind, ShellOpts, ShellOutput, ShellError, SessionError,
    };
    use alfred_proto::{Message, PermissionDecision};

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
        async fn execute(&self, _c: &alfred_core::CommandSpec, _o: &ShellOpts) -> Result<ShellOutput, ShellError> {
            Ok(ShellOutput { stdout: String::new(), stderr: String::new(), exit_code: 0, duration_ms: 0 })
        }
        fn supported_shells(&self) -> &[ShellKind] { &[] }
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

    struct HeadlessSess(alfred_proto::SessionId);
    #[async_trait]
    impl SessionHandle for HeadlessSess {
        fn id(&self) -> &alfred_proto::SessionId { &self.0 }
        async fn append_message(&self, _m: Message) -> Result<usize, SessionError> { Ok(0) }
        async fn active_messages(&self) -> Result<Vec<Message>, SessionError> { Ok(vec![]) }
        async fn estimate_tokens(&self) -> Result<u32, SessionError> { Ok(0) }
        fn mode(&self) -> SessionMode { SessionMode::Normal }
        async fn set_mode(&self, _m: SessionMode) {}
        fn injection(&self) -> &alfred_core::injection::InjectionChannels { unimplemented!() }
    }

    struct AllowAllPerm;
    #[async_trait]
    impl PermissionEngine for AllowAllPerm {
        async fn check(&self, _r: &PermissionRequest, _c: &Capabilities) -> Result<PermissionDecision, PermissionError> {
            Ok(PermissionDecision::Allow)
        }
        fn add_rule(&self, _r: PermissionRule) {}
        fn rules(&self) -> &[PermissionRule] { &[] }
    }

    struct NoopSandbox;
    #[async_trait]
    impl SandboxEngine for NoopSandbox {
        async fn validate_path(&self, _p: &std::path::Path, _m: alfred_core::AccessMode) -> Result<(), SandboxError> { Ok(()) }
        async fn validate_command(&self, _c: &alfred_core::CommandSpec) -> Result<(), SandboxError> { Ok(()) }
        async fn validate_network(&self, _h: &str) -> Result<(), SandboxError> { Ok(()) }
        fn platform_profile(&self) -> SandboxProfile { unimplemented!() }
    }

    struct EmptyConfig;
    impl ConfigSource for EmptyConfig {
        fn get(&self, _k: &str) -> Option<serde_json::Value> { None }
    }

    Capabilities::minimal(
        Arc::new(LocalFs),
        Arc::new(LocalShell),
        Arc::new(LocalExecEnv),
        Arc::new(HeadlessSess(alfred_proto::SessionId::new())),
        Arc::new(AllowAllPerm),
        Arc::new(NoopSandbox),
        Arc::new(EmptyConfig),
    )
}

/// Run server mode
pub async fn run_server(port: u16) -> Result<()> {
    info!("server mode: port={}", port);

    use std::sync::Arc;
    use alfred_server::{create_router, SessionManager, EngineHandle};

    let state = alfred_server::AppState {
        session_mgr: Arc::new(SessionManager::new()),
        engine: Arc::new(EngineHandle::new_mock()),
    };
    let router = create_router(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", port)).await?;
    info!("server listening on port {}", port);

    axum::serve(listener, router).await?;

    Ok(())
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