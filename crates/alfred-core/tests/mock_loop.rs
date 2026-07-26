//! Mock provider 单轮 loop 测试
//!
//! 验证 AgentLoop 状态机：单轮 text-only → Done

use std::sync::Arc;

use async_trait::async_trait;
use futures::stream::Stream;
use futures::StreamExt;
use parking_lot::RwLock;
use tokio_util::sync::CancellationToken;

use alfred_core::{
    AgentLoop, Capabilities, CommandSpec, ConfigSource,
    Conversation, ExecutionEnv, FileSystem, FileMetadata, FsError, LoopOptions, ModelCatalog,
    ModelRouter, Platform, PermissionEngine, PermissionRule, PermissionDecision, PermissionError,
    PermissionRequest, Provider, ProviderCaps, ProviderRequest, SandboxEngine,
    SandboxProfile, AccessMode, Session, SessionHandle, SessionMode, Shell, ShellKind, ShellOpts,
    ShellOutput, ShellError, ToolRegistry, UiSink, UiRequest, UiResponse,
    injection,
};
use alfred_core::provider::{ProviderCtx, ProviderStream};
use alfred_proto::{
    AgentEvent, ComplexityAssessor, ComplexityRouting,
    ModelCaps, ModelDesc, ModelTier, Pricing, RouterConfig, SessionConfig,
    SessionId, SessionError, SandboxError, StreamChunk, StopReason, SubagentModelPolicy, ThinkingFormat,
    ThinkingLevel, ThinkingLevelMap, ThinkingSpec, Usage, Message, ProviderError,
    PermissionRule as ProtoPermissionRule, CancelReason, ContentBlock, Role,
};

/// Mock Provider — 返回固定文本流
struct MockProvider {
    response_text: String,
}

#[async_trait]
impl Provider for MockProvider {
    async fn stream(
        &self,
        _req: &ProviderRequest,
        _ctx: &ProviderCtx,
    ) -> Result<ProviderStream, ProviderError> {
        let text = self.response_text.clone();
        let stream = futures::stream::iter(vec![
            Ok(StreamChunk::TextDelta(text)),
            Ok(StreamChunk::Stop(StopReason::EndTurn)),
        ]);
        Ok(Box::pin(stream))
    }

    fn capabilities(&self) -> ProviderCaps {
        ProviderCaps {
            supports_thinking: false,
            supports_vision: false,
            supports_cache_control: false,
            supports_tool_choice: false,
            max_context_tokens: 200000,
            max_output_tokens: 16384,
        }
    }

    fn models(&self) -> &[ModelDesc] {
        &[]
    }
}

/// Mock UiSink — 收集事件
struct MockUiSink {
    events: RwLock<Vec<AgentEvent>>,
}

#[async_trait]
impl UiSink for MockUiSink {
    async fn emit(&self, event: &AgentEvent) {
        self.events.write().push(event.clone());
    }

    async fn interact(&self, _req: &UiRequest) -> UiResponse {
        UiResponse::Cancelled {
            reason: CancelReason::UserCancelled,
        }
    }
}

/// Mock PermissionEngine — always allow
struct MockPermissionEngine;

#[async_trait]
impl PermissionEngine for MockPermissionEngine {
    async fn check(
        &self,
        _req: &PermissionRequest,
        _caps: &Capabilities,
    ) -> Result<PermissionDecision, PermissionError> {
        Ok(PermissionDecision::Allow)
    }

    fn add_rule(&self, _rule: PermissionRule) {}
    fn rules(&self) -> &[PermissionRule] {
        &[]
    }
}

/// Mock SandboxEngine — always allow
struct MockSandboxEngine;

#[async_trait]
impl SandboxEngine for MockSandboxEngine {
    async fn validate_path(&self, _: &std::path::Path, _: AccessMode) -> Result<(), SandboxError> {
        Ok(())
    }
    async fn validate_command(&self, _: &CommandSpec) -> Result<(), SandboxError> {
        Ok(())
    }
    async fn validate_network(&self, _: &str) -> Result<(), SandboxError> {
        Ok(())
    }
    fn platform_profile(&self) -> SandboxProfile {
        SandboxProfile::None
    }
}

/// Mock FileSystem
struct MockFileSystem;

#[async_trait]
impl FileSystem for MockFileSystem {
    async fn read(&self, _: &std::path::Path) -> Result<Vec<u8>, FsError> {
        Ok(vec![])
    }
    async fn write(&self, _: &std::path::Path, _: &[u8]) -> Result<(), FsError> {
        Ok(())
    }
    async fn list(&self, _: &std::path::Path, _: &str) -> Result<Vec<std::path::PathBuf>, FsError> {
        Ok(vec![])
    }
    async fn exists(&self, _: &std::path::Path) -> bool {
        false
    }
    async fn metadata(&self, _: &std::path::Path) -> Result<FileMetadata, FsError> {
        Err(FsError::NotFound("mock".to_string()))
    }
}

/// Mock Shell
struct MockShell;

#[async_trait]
impl Shell for MockShell {
    async fn execute(&self, _: &CommandSpec, _: &ShellOpts) -> Result<ShellOutput, ShellError> {
        Ok(ShellOutput {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: 0,
        })
    }
    fn supported_shells(&self) -> &[ShellKind] {
        &[]
    }
}

/// Mock ExecutionEnv
struct MockExecutionEnv {
    cwd: std::path::PathBuf,
}

impl ExecutionEnv for MockExecutionEnv {
    fn cwd(&self) -> &std::path::Path {
        &self.cwd
    }
    fn env_vars(&self) -> &std::collections::HashMap<String, String> {
        use std::collections::HashMap;
        static EMPTY: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
        EMPTY.get_or_init(HashMap::new)
    }
    fn platform(&self) -> Platform {
        Platform::Linux
    }
}

/// Mock ConfigSource
struct MockConfigSource;

impl ConfigSource for MockConfigSource {
    fn get(&self, _: &str) -> Option<serde_json::Value> {
        None
    }
}

/// Mock SessionHandle
struct MockSessionHandle {
    id: SessionId,
    messages: RwLock<Vec<Message>>,
}

#[async_trait]
impl SessionHandle for MockSessionHandle {
    fn id(&self) -> &SessionId {
        &self.id
    }
    async fn append_message(&self, msg: Message) -> Result<usize, SessionError> {
        let mut msgs = self.messages.write();
        let idx = msgs.len();
        msgs.push(msg);
        Ok(idx)
    }
    async fn active_messages(&self) -> Result<Vec<Message>, SessionError> {
        Ok(self.messages.read().clone())
    }
    async fn estimate_tokens(&self) -> Result<u32, SessionError> {
        Ok(0)
    }
    fn mode(&self) -> SessionMode {
        SessionMode::Normal
    }
    async fn set_mode(&self, _mode: SessionMode) {}
    fn injection(&self) -> &injection::InjectionChannels {
        unimplemented!("mock does not support injection")
    }
}

#[tokio::test]
async fn test_single_turn_text_only_loop() {
    // 准备 mock 组件
    let provider = Arc::new(MockProvider {
        response_text: "Hello from mock provider!".to_string(),
    });
    let ui = Arc::new(MockUiSink {
        events: RwLock::new(vec![]),
    });
    let tools = Arc::new(ToolRegistry::new());

    let session_handle = Arc::new(MockSessionHandle {
        id: SessionId::new(),
        messages: RwLock::new(vec![]),
    });

    let caps = Capabilities::minimal(
        Arc::new(MockFileSystem),
        Arc::new(MockShell),
        Arc::new(MockExecutionEnv {
            cwd: std::path::PathBuf::from("/tmp"),
        }),
        session_handle,
        Arc::new(MockPermissionEngine),
        Arc::new(MockSandboxEngine),
        Arc::new(MockConfigSource),
    );

    // ModelRouter（空 catalog）
    let catalog = Arc::new(ModelCatalog::new());
    catalog.register(ModelDesc {
        id: "mock-model".to_string(),
        provider: "mock".to_string(),
        display_name: "Mock Model".to_string(),
        tier: ModelTier::Standard,
        context_window: 200000,
        max_output_tokens: 16384,
        pricing: Pricing {
            input_per_mtok: 0.0,
            output_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
            cache_read_per_mtok: 0.0,
        },
        caps: ModelCaps {
            supports_vision: false,
            supports_tool_use: false,
            supports_cache_control: false,
            supports_parallel_tool_use: false,
            supports_thinking: false,
            supports_json_mode: false,
        },
        thinking: ThinkingSpec {
            format: ThinkingFormat::None,
            level_map: ThinkingLevelMap::default(),
            default_level: ThinkingLevel::Off,
        },
        aliases: vec![],
    });
    let router = Arc::new(ModelRouter::new(
        catalog,
        RouterConfig {
            default_model: "mock-model".to_string(),
            fallback_model: None,
            task_routing: std::collections::HashMap::new(),
            complexity_routing: ComplexityRouting {
                enabled: false,
                assessor: ComplexityAssessor::Heuristic,
                rules: vec![],
            },
            subagent_model: SubagentModelPolicy::Inherit,
        },
    ));

    // Session
    let sess = Arc::new(RwLock::new(Session {
        id: SessionId::new(),
        conversation: Conversation::new(),
        config: SessionConfig {
            model: None,
            fallback_model: None,
            thinking_level: None,
            max_iterations: 10,
            max_continuations: 3,
            cost_budget_usd: None,
            acceptance_spec: None,
        },
        usage: Usage::zero(),
        permission_rules: vec![],
        active_tools: std::collections::HashSet::new(),
        task_dag_id: None,
        goal_ref: None,
        mode: SessionMode::Normal,
        injection: injection::InjectionChannels {
            steer: tokio::sync::mpsc::channel(1).1,
            interrupt: CancellationToken::new(),
            follow_up: tokio::sync::mpsc::channel(1).1,
            next_turn: tokio::sync::mpsc::channel(1).1,
            mode: injection::QueueMode::All,
            steer_propagation: injection::SteerPropagation::None,
        },
        boundary: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }));

    let opts = LoopOptions::with_defaults();

    // 运行 loop
    let mut stream = AgentLoop::run(
        sess.clone(),
        provider,
        tools,
        caps,
        ui.clone(),
        router,
        opts,
    );

    // 收集事件
    let mut events = vec![];
    while let Some(result) = stream.next().await {
        match result {
            Ok(event) => {
                let is_done = matches!(event, AgentEvent::Done { .. });
                events.push(event);
                if is_done {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    // 验证：应该收到 MessageStart → MessageDelta → MessageStop → Usage → Done
    assert!(events.iter().any(|e| matches!(e, AgentEvent::MessageStart { .. })), "missing MessageStart");
    assert!(events.iter().any(|e| matches!(e, AgentEvent::MessageDelta { .. })), "missing MessageDelta");
    assert!(events.iter().any(|e| matches!(e, AgentEvent::MessageStop)), "missing MessageStop");
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Done { .. })), "missing Done");

    // 验证 session 中有 assistant 消息
    let sess_read = sess.read();
    assert!(!sess_read.conversation.messages.is_empty(), "no messages in session");
}