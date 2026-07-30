//! EngineHandle — 持有 server 级别的 provider/tools/router/caps 模板
//! 用于在 send_message 时构建并 spawn AgentLoop

use std::sync::Arc;

use parking_lot::RwLock;

use alfred_core::{
    AgentLoop, Capabilities, LoopOptions, ModelRouter, Provider, Session, SessionMode,
    ToolRegistry, UiSink, Conversation,
};
use alfred_proto::{
    Message, Role, ContentBlock, SessionConfig, SessionId, Usage,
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
    /// LoopOptions 模板——每次 spawn 时 clone
    pub loop_opts: LoopOptions,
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
            self.loop_opts.clone(),
        )
    }
}

impl EngineHandle {
    /// 生产环境构建——从环境变量读取 API key，注册全部工具，构建真实 caps
    pub fn new_production(workdir: std::path::PathBuf) -> Self {
        use async_trait::async_trait;
        use alfred_core::{
            Capabilities, ConfigSource, ExecutionEnv, FileSystem, FsError, FileMetadata,
            SessionHandle, SessionMode,
            Shell, ShellKind, ShellOpts, ShellOutput, ShellError, SessionError,
            ModelCatalog, ModelRouter,
            MemoryEngine,
            StdioMcpRegistry, NullEventSink,
        };
        use alfred_proto::{
            ModelDesc, ModelTier, ModelCaps, Pricing, ThinkingSpec,
            ThinkingFormat, ThinkingLevel, ThinkingLevelMap, RouterConfig,
            ComplexityRouting, ComplexityAssessor, SubagentModelPolicy,
            Message,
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
            tools.register("WebSearch", std::sync::Arc::new(WebSearchTool::new()));
            tools.register("WebFetch", std::sync::Arc::new(WebFetchTool::new()));
            tools.register("Skill", std::sync::Arc::new(SkillTool::new()));
            tools.register("PlanGate", std::sync::Arc::new(PlanGateTool::new()));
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

        // AgentTool — 注册带依赖的版本（可实际 spawn 子 agent）
        {
            use alfred_tools::AgentTool;
            let prompts = Arc::new({
                let reg = alfred_core::PromptRegistry::new();
                alfred_core::register_default_sections(&reg);
                reg
            });
            let agent_tool = AgentTool::new_with_deps(
                provider.clone(),
                router.clone(),
                prompts,
                tools.clone(),
            );
            tools.register("Agent", std::sync::Arc::new(agent_tool));
        }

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

        /// In-memory session handle — 真实存储消息，支持多轮对话
        struct ProdSess {
            id: alfred_proto::SessionId,
            messages: parking_lot::RwLock<Vec<Message>>,
            mode: parking_lot::RwLock<SessionMode>,
            injection: alfred_core::injection::InjectionChannels,
        }
        #[async_trait]
        impl SessionHandle for ProdSess {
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

        let (steer_tx, steer_rx) = tokio::sync::mpsc::channel::<alfred_core::injection::SteerRequest>(16);
        let (fu_tx, fu_rx) = tokio::sync::mpsc::channel::<String>(16);
        let (nt_tx, nt_rx) = tokio::sync::mpsc::channel::<String>(16);
        let _ = (steer_tx, fu_tx, nt_tx);

        // D-02 修复：使用 DefaultConfigEngine 加载 ~/.alfred/config.toml 和 .alfred/config.toml
        let config_dir = workdir.join(".alfred");
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        let user_config = std::path::Path::new(&home).join(".alfred").join("config.toml");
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
        let memory_db = workdir.join("alfred_memory.db");
        let memory_engine: Arc<dyn MemoryEngine> =
            match alfred_memory::SqliteMemoryEngine::open(&memory_db) {
                Ok(engine) => Arc::new(engine),
                Err(e) => {
                    tracing::warn!(error = ?e, "SqliteMemoryEngine open failed, falling back to InMemory");
                    Arc::new(alfred_memory::InMemoryMemoryEngine::new())
                }
            };

        let caps = Capabilities::builder(
            Arc::new(RealFs { root: workdir.clone() }),
            Arc::new(RealShell { cwd: workdir.clone() }),
            Arc::new(RealExecEnv { cwd: workdir.clone() }),
            Arc::new(ProdSess {
                id: alfred_proto::SessionId::new(),
                messages: parking_lot::RwLock::new(vec![]),
                mode: parking_lot::RwLock::new(SessionMode::Normal),
                injection: alfred_core::injection::InjectionChannels {
                    steer: steer_rx,
                    interrupt: CancellationToken::new(),
                    follow_up: fu_rx,
                    next_turn: nt_rx,
                    mode: alfred_core::injection::QueueMode::All,
                    steer_propagation: alfred_core::injection::SteerPropagation::None,
                },
            }),
            Arc::new(alfred_permission::DefaultPermissionEngine::new()),
            Arc::new(alfred_sandbox::DefaultSandboxEngine::new(alfred_sandbox::SandboxConfig::default())),
            memory_engine,
            Arc::new(alfred_perception::FileBasedPerceptionEngine::new(&workdir)),
            Arc::new(alfred_verification::DefaultVerificationEngine::new()),
            Arc::new(StdioMcpRegistry::new()),
            Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
            Arc::new(ConfigEngineAdapter::new(config_engine)),
            Arc::new(NullEventSink::new()),
        );

        // 注入 SqliteEventLog（事件落盘）
        let trace_db = workdir.join("alfred_trace.db");
        let event_sink: Arc<dyn alfred_core::EventSink> = Arc::new(
            alfred_infra::SqliteEventLog::open(&trace_db, uuid::Uuid::new_v4().to_string())
                .unwrap_or_else(|_| alfred_infra::SqliteEventLog::in_memory(uuid::Uuid::new_v4().to_string()).unwrap())
        );
        let caps = caps.with_event_sink(event_sink);

        Self { provider, tools, router, caps_template: caps, loop_opts: LoopOptions::with_defaults() }
    }

    /// 从本地 LLM 配置构建（用于评测/本地部署）
    ///
    /// token 直接传入，不通过环境变量间接传递（避免 unsafe set_var）。
    pub fn new_from_llm_config(
        workdir: std::path::PathBuf,
        base_url: &str,
        model: &str,
        auth_mode: &str,
        token: Option<&str>,
        profile_id: Option<&str>,
    ) -> Self {
        let provider: Arc<dyn Provider> = {
            let p = if auth_mode == "bearer" {
                alfred_infra::AnthropicProvider::with_bearer_auth(base_url)
            } else {
                alfred_infra::AnthropicProvider::with_base_url(base_url)
            };
            let p = if let Some(pid) = profile_id { p.with_profile_id(pid) } else { p };
            Arc::new(p)
        };

        // 复用 new_production 的 caps 构建逻辑
        let mut engine = Self::new_production(workdir);
        engine.provider = provider;

        // 重建 catalog/router 使用配置的 model
        use alfred_proto::{ModelDesc, ModelTier, ModelCaps, Pricing, ThinkingSpec, ThinkingFormat, ThinkingLevel, ThinkingLevelMap, RouterConfig, ComplexityRouting, ComplexityAssessor, SubagentModelPolicy};
        let catalog = Arc::new(alfred_core::ModelCatalog::new());
        catalog.register(ModelDesc {
            id: model.to_string(), provider: "local".to_string(),
            display_name: model.to_string(), tier: ModelTier::Standard,
            context_window: 128000, max_output_tokens: 8192,
            pricing: Pricing { input_per_mtok: 0.0, output_per_mtok: 0.0, cache_write_per_mtok: 0.0, cache_read_per_mtok: 0.0 },
            caps: ModelCaps { supports_vision: false, supports_tool_use: true, supports_cache_control: false, supports_parallel_tool_use: true, supports_thinking: false, supports_json_mode: false },
            thinking: ThinkingSpec { format: ThinkingFormat::None, level_map: ThinkingLevelMap::default(), default_level: ThinkingLevel::Off },
            aliases: vec![],
        });
        engine.router = Arc::new(alfred_core::ModelRouter::new(catalog, RouterConfig {
            default_model: model.to_string(),
            fallback_model: None,
            task_routing: std::collections::HashMap::new(),
            complexity_routing: ComplexityRouting { enabled: false, assessor: ComplexityAssessor::Heuristic, rules: vec![] },
            subagent_model: SubagentModelPolicy::Inherit,
        }));

        // 注入 credential 到 loop_opts
        let mut opts = LoopOptions::with_defaults();
        opts.model = Some(model.to_string());
        opts.credential = token
            .filter(|s| !s.is_empty())
            .map(|t| alfred_proto::Credential::OAuth { token: t.to_string(), refresh_token: None })
            .unwrap_or(alfred_proto::Credential::None);
        engine.loop_opts = opts;
        engine
    }
}