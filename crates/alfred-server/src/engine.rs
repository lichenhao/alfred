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

use crate::session_mgr::SessionChannel;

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
        session_id: SessionId,
        channel: Arc<SessionChannel>,
        user_message: String,
    ) -> alfred_core::AgentStream {
        let injection = channel.build_injection();

        // 构建 Session
        let sess = Arc::new(RwLock::new(Session {
            id: session_id,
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

        // 构建 UiSink（转发事件到 SessionChannel + 处理交互）
        let ui: Arc<dyn UiSink> = Arc::new(ChannelUiSink {
            event_tx: channel.event_tx.clone(),
        });

        // clone caps for spawn
        let caps = self.caps_template.clone_for_spawn();

        AgentLoop::run(
            sess, self.provider.clone(), self.tools.clone(),
            caps, ui, self.router.clone(),
            LoopOptions::with_defaults(),
        )
    }
}

/// ChannelUiSink — 转发 UiSink 调用到 event channel
struct ChannelUiSink {
    event_tx: tokio::sync::mpsc::Sender<AgentEvent>,
}

#[async_trait::async_trait]
impl UiSink for ChannelUiSink {
    async fn emit(&self, event: &AgentEvent) {
        let _ = self.event_tx.send(event.clone()).await;
    }

    async fn interact(&self, req: &alfred_proto::UiRequest) -> alfred_proto::UiResponse {
        // server 模式：默认允许/接受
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

impl EngineHandle {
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