//! EngineHandle — 持有 server 级别的 provider/tools/router/caps 模板
//! 用于在 send_message 时构建并 spawn AgentLoop

use std::sync::Arc;

use parking_lot::RwLock;

use alfred_core::{
    AgentLoop, Capabilities, LoopOptions, ModelRouter, Provider, Session, SessionMode,
    ToolRegistry, UiSink, Conversation,
};
use alfred_core::injection::InjectionChannels;
use alfred_proto::{
    AgentEvent, Message, Role, ContentBlock, SessionConfig, SessionId, Usage,
};

use crate::session_mgr::{SessionChannel, SessionManager};
use crate::ui_sink::ServerUiSink;

/// 引擎模板（server 级共享）
pub struct EngineHandle {
    pub provider: Arc<dyn Provider>,
    pub tools: Arc<ToolRegistry>,
    pub router: Arc<ModelRouter>,
    /// caps 模板——每次 spawn 时 clone_for_spawn
    pub caps_template: Capabilities,
}

impl EngineHandle {
    /// 构建 AgentLoop 并返回事件流
    /// 调用方负责消费流（用于 SSE 响应）
    pub fn start_run(
        &self,
        session_mgr: Arc<SessionManager>,
        tenant_id: String,
        session_id: SessionId,
        channel: Arc<SessionChannel>,
        user_message: String,
    ) -> alfred_core::AgentStream {
        let injection = channel.build_injection();

        // 构建 Session
        let sess = Arc::new(RwLock::new(Session {
            id: session_id.clone(),
            conversation: Conversation {
                messages: vec![Message {
                    role: Role::User,
                    content: vec![ContentBlock::Text(user_message)],
                    interrupted: false,
                    metadata: None,
                }],
                boundary: 0,
                task_anchors: std::collections::HashSet::new(),
            },
            config: SessionConfig {
                model: None,
                fallback_model: None,
                thinking_level: None,
                max_iterations: 50,
                max_continuations: 5,
                cost_budget_usd: None,
                acceptance_spec: None,
            },
            usage: Usage::zero(),
            permission_rules: vec![],
            active_tools: std::collections::HashSet::new(),
            task_dag_id: None,
            goal_ref: None,
            mode: SessionMode::Normal,
            injection,
            boundary: 0,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }));

        // 构建 UiSink：使用 ServerUiSink（真实 SSE + oneshot + 超时）
        let ui: Arc<dyn UiSink> = Arc::new(ServerUiSink::new(
            session_mgr,
            tenant_id,
            session_id,
            channel.event_tx.clone(),
        ));

        // clone caps for spawn
        let caps = self.caps_template.clone_for_spawn();

        AgentLoop::run(
            sess, self.provider.clone(), self.tools.clone(),
            caps, ui, self.router.clone(),
            LoopOptions::with_defaults(),
        )
    }
}

impl EngineHandle {
    /// 生产环境构建——从环境变量读取 API key，注册全部工具，构建真实 caps
    pub fn new_production(workdir: std::path::PathBuf) -> Self {
        use async_trait::async_trait;
        use alfred_core::{
            Capabilities, ConfigSource, ExecutionEnv, FileSystem, FsError, FileMetadata,
            PermissionEngine, PermissionError, PermissionRequest, PermissionRule,
            SandboxEngine, SandboxProfile, SandboxError, SessionHandle, SessionMode,
            Shell, ShellKind, ShellOpts, ShellOutput, ShellError, SessionError,
            ModelCatalog, ModelRouter, PromptRegistry, register_default_sections,
        };
        use alfred_proto::{
            ModelDesc, ModelTier, ModelCaps, Pricing, ThinkingSpec,
            ThinkingFormat, ThinkingLevel, ThinkingLevelMap, RouterConfig,
            ComplexityRouting, ComplexityAssessor, SubagentModelPolicy,
            Message, PermissionDecision,
        };
        use tokio_util::sync::CancellationToken;

        // Provider from env
        let provider: Arc<dyn Provider> = Arc::new(
            alfred_infra::AnthropicProvider::from_env()
                .unwrap_or_else(|| alfred_infra::AnthropicProvider::new())
        );

        // Tools — register all built-in tools
        let tools = ToolRegistry::new();
        {
            use alfred_tools::*;
            tools.register("Read", std::sync::Arc::new(ReadTool::new()));
            tools.register("Write", std::sync::Arc::new(WriteTool::new()));
            tools.register("Edit", std::sync::Arc::new(EditTool::new()));
            tools.register("Glob", std::sync::Arc::new(GlobTool::new()));
            tools.register("Grep", std::sync::Arc::new(GrepTool::new()));
            tools.register("Bash", std::sync::Arc::new(BashTool::new()));
            tools.register("Task", std::sync::Arc::new(TaskTool::new()));
            tools.register("MemoryStore", std::sync::Arc::new(MemoryStoreTool::new()));
            tools.register("AskUser", std::sync::Arc::new(AskUserTool::new()));
        }
        let tools = Arc::new(tools);

        // Model catalog
        let catalog = Arc::new(ModelCatalog::new());
        let model_id = std::env::var("ALFRED_MODEL").unwrap_or_else(|_| "claude-sonnet-4-20250514".to_string());
        catalog.register(ModelDesc {
            id: model_id.clone(), provider: "anthropic".to_string(),
            display_name: model_id.clone(), tier: ModelTier::Standard,
            context_window: 200000, max_output_tokens: 16384,
            pricing: Pricing { input_per_mtok: 3.0, output_per_mtok: 15.0, cache_write_per_mtok: 3.75, cache_read_per_mtok: 0.3 },
            caps: ModelCaps { supports_vision: true, supports_tool_use: true, supports_cache_control: true, supports_parallel_tool_use: true, supports_thinking: false, supports_json_mode: false },
            thinking: ThinkingSpec { format: ThinkingFormat::None, level_map: ThinkingLevelMap::default(), default_level: ThinkingLevel::Off },
            aliases: vec![],
        });
        let router = Arc::new(ModelRouter::new(catalog, RouterConfig {
            default_model: model_id, fallback_model: None,
            task_routing: std::collections::HashMap::new(),
            complexity_routing: ComplexityRouting { enabled: false, assessor: ComplexityAssessor::Heuristic, rules: vec![] },
            subagent_model: SubagentModelPolicy::Inherit,
        }));

        // Real caps
        struct RealFs { root: std::path::PathBuf }
        #[async_trait]
        impl FileSystem for RealFs {
            async fn read(&self, p: &std::path::Path) -> Result<Vec<u8>, FsError> {
                let full = if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) };
                std::fs::read(&full).map_err(|e| FsError::Io(format!("{}: {}", full.display(), e)))
            }
            async fn write(&self, p: &std::path::Path, d: &[u8]) -> Result<(), FsError> {
                let full = if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) };
                std::fs::write(&full, d).map_err(|e| FsError::Io(format!("{}: {}", full.display(), e)))
            }
            async fn list(&self, d: &std::path::Path, _pat: &str) -> Result<Vec<std::path::PathBuf>, FsError> {
                let full = if d.is_absolute() { d.to_path_buf() } else { self.root.join(d) };
                let mut result = vec![];
                if let Ok(entries) = std::fs::read_dir(&full) {
                    for entry in entries.flatten() { result.push(entry.path()); }
                }
                Ok(result)
            }
            async fn exists(&self, p: &std::path::Path) -> bool {
                let full = if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) };
                full.exists()
            }
            async fn metadata(&self, p: &std::path::Path) -> Result<FileMetadata, FsError> {
                let full = if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) };
                let m = std::fs::metadata(&full).map_err(|e| FsError::Io(format!("{}: {}", full.display(), e)))?;
                Ok(FileMetadata { size: m.len(), is_dir: m.is_dir(), is_read_only: m.permissions().readonly(), modified: m.modified().ok().map(|t| chrono::DateTime::<chrono::Utc>::from(t)) })
            }
        }

        struct RealShell { cwd: std::path::PathBuf }
        #[async_trait]
        impl Shell for RealShell {
            async fn execute(&self, cmd: &alfred_core::CommandSpec, opts: &ShellOpts) -> Result<ShellOutput, ShellError> {
                let start = std::time::Instant::now();
                let mut command = if cfg!(windows) {
                    let mut c = tokio::process::Command::new("cmd");
                    c.arg("/C").arg(&cmd.program).args(&cmd.args);
                    c
                } else {
                    let mut c = tokio::process::Command::new(&cmd.program);
                    c.args(&cmd.args);
                    c
                };
                command.current_dir(&self.cwd);
                if let Some(cwd) = &opts.cwd { command.current_dir(cwd); }
                let output = command.output().await
                    .map_err(|e| ShellError::ExecutionFailed(format!("{}: {}", cmd.program, e)))?;
                Ok(ShellOutput {
                    stdout: String::from_utf8_lossy(&output.stdout).to_string(),
                    stderr: String::from_utf8_lossy(&output.stderr).to_string(),
                    exit_code: output.status.code().unwrap_or(-1),
                    duration_ms: start.elapsed().as_millis() as u64,
                })
            }
            fn supported_shells(&self) -> &[ShellKind] { &[ShellKind::Bash] }
        }

        struct RealExecEnv { cwd: std::path::PathBuf }
        impl ExecutionEnv for RealExecEnv {
            fn cwd(&self) -> &std::path::Path { &self.cwd }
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
            fn platform_profile(&self) -> SandboxProfile { SandboxProfile::None }
        }

        struct ProdSess {
            id: alfred_proto::SessionId,
            injection: alfred_core::injection::InjectionChannels,
        }
        #[async_trait]
        impl SessionHandle for ProdSess {
            fn id(&self) -> &alfred_proto::SessionId { &self.id }
            async fn append_message(&self, _m: Message) -> Result<usize, SessionError> { Ok(0) }
            async fn active_messages(&self) -> Result<Vec<Message>, SessionError> { Ok(vec![]) }
            async fn estimate_tokens(&self) -> Result<u32, SessionError> { Ok(0) }
            fn mode(&self) -> SessionMode { SessionMode::Normal }
            async fn set_mode(&self, _m: SessionMode) {}
            fn injection(&self) -> &alfred_core::injection::InjectionChannels { &self.injection }
        }

        struct StaticConfig { model: String }
        impl ConfigSource for StaticConfig {
            fn get(&self, key: &str) -> Option<serde_json::Value> {
                match key {
                    "model" => Some(serde_json::Value::String(self.model.clone())),
                    _ => None,
                }
            }
        }

        let (steer_tx, steer_rx) = tokio::sync::mpsc::channel::<alfred_core::injection::SteerRequest>(16);
        let (fu_tx, fu_rx) = tokio::sync::mpsc::channel::<String>(16);
        let (nt_tx, nt_rx) = tokio::sync::mpsc::channel::<String>(16);
        let _ = (steer_tx, fu_tx, nt_tx);

        let caps = Capabilities::minimal(
            Arc::new(RealFs { root: workdir.clone() }),
            Arc::new(RealShell { cwd: workdir.clone() }),
            Arc::new(RealExecEnv { cwd: workdir }),
            Arc::new(ProdSess {
                id: alfred_proto::SessionId::new(),
                injection: alfred_core::injection::InjectionChannels {
                    steer: steer_rx,
                    interrupt: CancellationToken::new(),
                    follow_up: fu_rx,
                    next_turn: nt_rx,
                    mode: alfred_core::injection::QueueMode::All,
                    steer_propagation: alfred_core::injection::SteerPropagation::None,
                },
            }),
            Arc::new(AllowAllPerm),
            Arc::new(NoopSandbox),
            Arc::new(StaticConfig { model: std::env::var("ALFRED_MODEL").unwrap_or_else(|_| "claude-sonnet-4-20250514".to_string()) }),
        );

        Self { provider, tools, router, caps_template: caps }
    }

    /// 测试用 mock 构建辅助
    pub fn new_mock() -> Self {
        use async_trait::async_trait;
        use alfred_core::provider::{Provider, ProviderCtx, ProviderStream};
        use alfred_proto::{
            ProviderError, ProviderRequest, StreamChunk, StopReason,
            ModelDesc, ModelTier, ModelCaps, Pricing, ThinkingSpec,
            ThinkingFormat, ThinkingLevel, ThinkingLevelMap, RouterConfig,
            ComplexityRouting, ComplexityAssessor, SubagentModelPolicy,
        };
        use alfred_core::{ModelCatalog, ModelRouter};

        struct MockProvider;
        #[async_trait]
        impl Provider for MockProvider {
            async fn stream(&self, _req: &ProviderRequest, _ctx: &ProviderCtx) -> Result<ProviderStream, ProviderError> {
                let stream = futures::stream::iter(vec![
                    Ok(StreamChunk::TextDelta("mock".to_string())),
                    Ok(StreamChunk::Stop(StopReason::EndTurn)),
                ]);
                Ok(Box::pin(stream))
            }
            fn capabilities(&self) -> alfred_core::ProviderCaps {
                alfred_core::ProviderCaps {
                    supports_thinking: false, supports_vision: false,
                    supports_cache_control: false, supports_tool_choice: false,
                    max_context_tokens: 200000, max_output_tokens: 16384,
                }
            }
            fn models(&self) -> &[ModelDesc] { &[] }
        }

        let provider: Arc<dyn Provider> = Arc::new(MockProvider);
        let tools = Arc::new(alfred_core::ToolRegistry::new());

        let catalog = Arc::new(ModelCatalog::new());
        catalog.register(ModelDesc {
            id: "mock".to_string(), provider: "mock".to_string(),
            display_name: "Mock".to_string(), tier: ModelTier::Standard,
            context_window: 200000, max_output_tokens: 16384,
            pricing: Pricing { input_per_mtok: 0.0, output_per_mtok: 0.0, cache_write_per_mtok: 0.0, cache_read_per_mtok: 0.0 },
            caps: ModelCaps { supports_vision: false, supports_tool_use: false, supports_cache_control: false, supports_parallel_tool_use: false, supports_thinking: false, supports_json_mode: false },
            thinking: ThinkingSpec { format: ThinkingFormat::None, level_map: ThinkingLevelMap::default(), default_level: ThinkingLevel::Off },
            aliases: vec![],
        });
        let router = Arc::new(ModelRouter::new(catalog, RouterConfig {
            default_model: "mock".to_string(), fallback_model: None,
            task_routing: std::collections::HashMap::new(),
            complexity_routing: ComplexityRouting { enabled: false, assessor: ComplexityAssessor::Heuristic, rules: vec![] },
            subagent_model: SubagentModelPolicy::Inherit,
        }));

        use alfred_core::{
            Capabilities, ConfigSource, ExecutionEnv, FileSystem, FsError, FileMetadata,
            PermissionEngine, PermissionError, PermissionRequest, PermissionRule,
            SandboxEngine, SandboxProfile, SandboxError, SessionHandle, SessionMode,
            Shell, ShellKind, ShellOpts, ShellOutput, ShellError, SessionError,
        };
        use alfred_proto::{Message, PermissionDecision};

        struct MockFs;
        #[async_trait::async_trait]
        impl FileSystem for MockFs {
            async fn read(&self, _p: &std::path::Path) -> Result<Vec<u8>, FsError> { Ok(vec![]) }
            async fn write(&self, _p: &std::path::Path, _d: &[u8]) -> Result<(), FsError> { Ok(()) }
            async fn list(&self, _d: &std::path::Path, _p: &str) -> Result<Vec<std::path::PathBuf>, FsError> { Ok(vec![]) }
            async fn exists(&self, _p: &std::path::Path) -> bool { false }
            async fn metadata(&self, _p: &std::path::Path) -> Result<FileMetadata, FsError> {
                Ok(FileMetadata { size: 0, is_dir: false, is_read_only: false, modified: None })
            }
        }
        struct MockShell;
        #[async_trait::async_trait]
        impl Shell for MockShell {
            async fn execute(&self, _c: &alfred_core::CommandSpec, _o: &ShellOpts) -> Result<ShellOutput, ShellError> {
                Ok(ShellOutput { stdout: String::new(), stderr: String::new(), exit_code: 0, duration_ms: 0 })
            }
            fn supported_shells(&self) -> &[ShellKind] { &[] }
        }
        struct MockExecEnv;
        impl ExecutionEnv for MockExecEnv {
            fn cwd(&self) -> &std::path::Path { std::path::Path::new("/tmp") }
            fn env_vars(&self) -> &std::collections::HashMap<String, String> { static EMPTY: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new(); EMPTY.get_or_init(|| std::collections::HashMap::new()) }
            fn platform(&self) -> alfred_core::Platform { alfred_core::Platform::Linux }
        }
        struct MockSess(alfred_proto::SessionId);
        #[async_trait::async_trait]
        impl SessionHandle for MockSess {
            fn id(&self) -> &alfred_proto::SessionId { &self.0 }
            async fn append_message(&self, _m: Message) -> Result<usize, SessionError> { Ok(0) }
            async fn active_messages(&self) -> Result<Vec<Message>, SessionError> { Ok(vec![]) }
            async fn estimate_tokens(&self) -> Result<u32, SessionError> { Ok(0) }
            fn mode(&self) -> SessionMode { SessionMode::Normal }
            async fn set_mode(&self, _m: SessionMode) {}
            fn injection(&self) -> &alfred_core::injection::InjectionChannels { unimplemented!() }
        }
        struct MockPerm;
        #[async_trait::async_trait]
        impl PermissionEngine for MockPerm {
            async fn check(&self, _r: &PermissionRequest, _c: &Capabilities) -> Result<PermissionDecision, PermissionError> {
                Ok(PermissionDecision::Allow)
            }
            fn add_rule(&self, _r: PermissionRule) {}
            fn rules(&self) -> &[PermissionRule] { &[] }
        }
        struct MockSandbox;
        #[async_trait::async_trait]
        impl SandboxEngine for MockSandbox {
            async fn validate_path(&self, _p: &std::path::Path, _m: alfred_core::AccessMode) -> Result<(), SandboxError> { Ok(()) }
            async fn validate_command(&self, _c: &alfred_core::CommandSpec) -> Result<(), SandboxError> { Ok(()) }
            async fn validate_network(&self, _h: &str) -> Result<(), SandboxError> { Ok(()) }
            fn platform_profile(&self) -> SandboxProfile { unimplemented!() }
        }
        struct MockConfig;
        impl ConfigSource for MockConfig {
            fn get(&self, _k: &str) -> Option<serde_json::Value> { None }
        }

        let caps = Capabilities::minimal(
            Arc::new(MockFs), Arc::new(MockShell), Arc::new(MockExecEnv),
            Arc::new(MockSess(alfred_proto::SessionId::new())),
            Arc::new(MockPerm), Arc::new(MockSandbox),
            Arc::new(MockConfig),
        );

        Self { provider, tools, router, caps_template: caps }
    }
}