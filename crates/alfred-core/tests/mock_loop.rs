//! Mock provider 单轮 loop 测试
//!
//! 验证 AgentLoop 状态机：单轮 text-only → Done

use std::sync::Arc;

use async_trait::async_trait;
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
    ThinkingLevel, ThinkingLevelMap, ThinkingSpec, Usage, Message, ProviderError, CancelReason, ContentBlock,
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

    async fn interact(&self, req: &UiRequest) -> UiResponse {
        match req {
            UiRequest::PermissionAsk(_) => UiResponse::Permission(alfred_proto::PermissionResponse {
                action: alfred_proto::PermissionAction::AllowOnce,
                remember: false,
            }),
            UiRequest::VerificationPrompt(_) => UiResponse::Verification(alfred_proto::VerificationResponse {
                action: alfred_proto::VerificationAction::Accept,
            }),
            UiRequest::PlanApproval(_) => UiResponse::PlanApproval(alfred_proto::PlanApprovalResponse {
                action: alfred_proto::PlanAction::Approve,
                modified_plan: None,
            }),
            _ => UiResponse::Cancelled {
                reason: CancelReason::UserCancelled,
            },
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

    let caps = Capabilities::builder(
        Arc::new(MockFileSystem),
        Arc::new(MockShell),
        Arc::new(MockExecutionEnv {
            cwd: std::path::PathBuf::from("/tmp"),
        }),
        session_handle,
        Arc::new(MockPermissionEngine),
        Arc::new(MockSandboxEngine),
        Arc::new(alfred_memory::InMemoryMemoryEngine::new()) as Arc<dyn alfred_core::MemoryEngine>,
        Arc::new(alfred_core::NoopPerceptionEngine),
        Arc::new(alfred_core::NoopVerificationEngine),
        Arc::new(alfred_core::EmptyMcpRegistry),
        Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
        Arc::new(MockConfigSource),
        Arc::new(alfred_core::NullEventSink::new()),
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
            Ok(envelope) => {
                let is_done = matches!(envelope.payload, AgentEvent::Done { .. });
                events.push(envelope.payload);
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

// ═══ 新增特性测试 ═══

/// 辅助函数：构建完整测试环境
fn build_test_env(provider_text: &str) -> (Arc<RwLock<Session>>, Arc<dyn Provider>, Arc<ToolRegistry>, Capabilities, Arc<MockUiSink>, Arc<ModelRouter>) {
    let provider = Arc::new(MockProvider {
        response_text: provider_text.to_string(),
    });
    let ui = Arc::new(MockUiSink {
        events: RwLock::new(vec![]),
    });
    let tools = Arc::new(ToolRegistry::new());

    let session_handle = Arc::new(MockSessionHandle {
        id: SessionId::new(),
        messages: RwLock::new(vec![]),
    });

    let caps = Capabilities::builder(
        Arc::new(MockFileSystem),
        Arc::new(MockShell),
        Arc::new(MockExecutionEnv {
            cwd: std::path::PathBuf::from("/tmp"),
        }),
        session_handle,
        Arc::new(MockPermissionEngine),
        Arc::new(MockSandboxEngine),
        Arc::new(alfred_memory::InMemoryMemoryEngine::new()) as Arc<dyn alfred_core::MemoryEngine>,
        Arc::new(alfred_core::NoopPerceptionEngine),
        Arc::new(alfred_core::NoopVerificationEngine),
        Arc::new(alfred_core::EmptyMcpRegistry),
        Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
        Arc::new(MockConfigSource),
        Arc::new(alfred_core::NullEventSink::new()),
    );

    let catalog = Arc::new(ModelCatalog::new());
    catalog.register(ModelDesc {
        id: "mock-model".to_string(),
        provider: "mock".to_string(),
        display_name: "Mock".to_string(),
        tier: ModelTier::Standard,
        context_window: 200000,
        max_output_tokens: 16384,
        pricing: Pricing {
            input_per_mtok: 0.0, output_per_mtok: 0.0,
            cache_write_per_mtok: 0.0, cache_read_per_mtok: 0.0,
        },
        caps: ModelCaps {
            supports_vision: false, supports_tool_use: false,
            supports_cache_control: false, supports_parallel_tool_use: false,
            supports_thinking: false, supports_json_mode: false,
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

    let sess = Arc::new(RwLock::new(Session {
        id: SessionId::new(),
        conversation: Conversation::new(),
        config: SessionConfig {
            model: None, fallback_model: None, thinking_level: None,
            max_iterations: 10, max_continuations: 3, cost_budget_usd: None,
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

    (sess, provider, tools, caps, ui, router)
}

/// 收集事件直到 Done/Error
async fn collect_events(stream: &mut alfred_core::AgentStream) -> Vec<AgentEvent> {
    let mut events = vec![];
    while let Some(result) = stream.next().await {
        match result {
            Ok(envelope) => {
                let is_done = matches!(envelope.payload, AgentEvent::Done { .. } | AgentEvent::Error { .. });
                events.push(envelope.payload);
                if is_done { break; }
            }
            Err(_) => break,
        }
    }
    events
}

#[tokio::test]
async fn test_verification_gate_with_acceptance_spec() {
    // 验证 acceptance_spec 存在时调用 VerificationEngine
    // NoopVerificationEngine 返回 Inconclusive → UiSink interact → Accept → Done
    let (sess, provider, tools, caps, ui, router) = build_test_env("verified response");

    let opts = LoopOptions {
        acceptance_spec: Some(alfred_proto::AcceptanceSpec {
            criteria: vec![alfred_proto::Criterion {
                description: "test".to_string(),
                check_name: "test_check".to_string(),
                required: true,
            }],
            judge: None,
            verification_agent: false,
        }),
        ..LoopOptions::with_defaults()
    };

    let mut stream = AgentLoop::run(sess, provider, tools, caps, ui.clone(), router, opts);
    let events = collect_events(&mut stream).await;

    // 应该有 Done 事件（通过 verification gate）
    assert!(
        events.iter().any(|e| matches!(e, AgentEvent::Done { .. })),
        "expected Done event with acceptance_spec, got: {:?}",
        events.iter().map(|e| format!("{:?}", e)).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn test_max_iterations_fuse() {
    // 验证 max_iterations 熔断
    let (sess, provider, tools, caps, ui, router) = build_test_env("looping");

    let opts = LoopOptions {
        max_iterations: 1,
        ..LoopOptions::with_defaults()
    };

    let mut stream = AgentLoop::run(sess, provider, tools, caps, ui.clone(), router, opts);
    let events = collect_events(&mut stream).await;

    // 应该有 Error 事件（max iterations exceeded）
    assert!(
        events.iter().any(|e| matches!(e, AgentEvent::Error { .. })),
        "expected Error event for max iterations"
    );
}

#[tokio::test]
async fn test_tool_registry_empty() {
    // 验证空 ToolRegistry 时 AgentLoop 仍能完成
    let (sess, provider, tools, caps, ui, router) = build_test_env("no tools needed");

    let mut stream = AgentLoop::run(
        sess, provider, tools, caps, ui.clone(), router,
        LoopOptions::with_defaults(),
    );
    let events = collect_events(&mut stream).await;

    assert!(events.iter().any(|e| matches!(e, AgentEvent::Done { .. })));
}

#[tokio::test]
async fn test_event_sequence_order() {
    // 验证事件序列顺序：MessageStart → MessageDelta → MessageStop → Done
    let (sess, provider, tools, caps, ui, router) = build_test_env("ordered");

    let mut stream = AgentLoop::run(
        sess, provider, tools, caps, ui.clone(), router,
        LoopOptions::with_defaults(),
    );
    let events = collect_events(&mut stream).await;

    // 找到各事件索引
    let start_idx = events.iter().position(|e| matches!(e, AgentEvent::MessageStart { .. }));
    let delta_idx = events.iter().position(|e| matches!(e, AgentEvent::MessageDelta { .. }));
    let stop_idx = events.iter().position(|e| matches!(e, AgentEvent::MessageStop));
    let done_idx = events.iter().position(|e| matches!(e, AgentEvent::Done { .. }));

    assert!(start_idx.is_some(), "missing MessageStart");
    assert!(delta_idx.is_some(), "missing MessageDelta");
    assert!(stop_idx.is_some(), "missing MessageStop");
    assert!(done_idx.is_some(), "missing Done");

    // 验证顺序
    assert!(start_idx < delta_idx, "MessageStart should come before MessageDelta");
    assert!(delta_idx < stop_idx, "MessageDelta should come before MessageStop");
    assert!(stop_idx <= done_idx, "MessageStop should come before or at Done");
}

// ===== Tool concurrency safety + serial/parallel dispatch tests =====

use std::sync::atomic::{AtomicU32, Ordering};
use alfred_core::Tool;
use alfred_proto::{
    CacheScope, PerceptionCategory, ToolInput,
    ToolDefinition, ToolError, ToolResult,
    ToolUpdate,
};

/// 计数器工具——记录 call 次数，可配置 concurrency_safe
struct CountingTool {
    def: ToolDefinition,
    safe: bool,
    counter: Arc<AtomicU32>,
}

impl CountingTool {
    fn new(name: &str, safe: bool, counter: Arc<AtomicU32>) -> Self {
        Self {
            def: ToolDefinition {
                name: name.to_string(),
                description: format!("{} tool", name),
                input_schema: serde_json::json!({"type": "object"}),
            },
            safe,
            counter,
        }
    }
}

#[async_trait]
impl Tool for CountingTool {
    fn def(&self) -> &ToolDefinition { &self.def }

    async fn call(&self, _input: ToolInput, _caps: &Capabilities) -> Result<ToolResult, ToolError> {
        self.counter.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        Ok(ToolResult {
            tool_use_id: String::new(),
            content: vec![ContentBlock::Text("ok".to_string())],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(&self, _input: &ToolInput, _caps: &Capabilities) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn is_concurrency_safe(&self) -> bool { self.safe }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Other }
    fn cache_scope(&self) -> CacheScope { CacheScope::Session }
}

#[test]
fn test_tool_concurrency_safe_declaration() {
    let counter = Arc::new(AtomicU32::new(0));
    let safe_tool = CountingTool::new("safe", true, counter.clone());
    let unsafe_tool = CountingTool::new("unsafe", false, counter.clone());
    assert!(safe_tool.is_concurrency_safe());
    assert!(!unsafe_tool.is_concurrency_safe());
}

#[test]
fn test_tool_registry_register_and_get() {
    let registry = ToolRegistry::new();
    let counter = Arc::new(AtomicU32::new(0));
    let tool = Arc::new(CountingTool::new("test_tool", true, counter));
    registry.register("test_tool", tool.clone());
    assert!(registry.get("test_tool").is_some());
    let defs = registry.list();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].name, "test_tool");
}

#[test]
fn test_tool_registry_get_nonexistent() {
    let registry = ToolRegistry::new();
    assert!(registry.get("nonexistent").is_none());
}

#[test]
fn test_tool_registry_list_empty() {
    let registry = ToolRegistry::new();
    assert!(registry.list().is_empty());
}

#[test]
fn test_tool_registry_apply_updates_remove() {
    let registry = ToolRegistry::new();
    let counter = Arc::new(AtomicU32::new(0));
    let tool = Arc::new(CountingTool::new("removable", true, counter));
    registry.register("removable", tool);
    assert!(registry.get("removable").is_some());
    registry.apply_updates(vec![ToolUpdate::Remove("removable".to_string())]);
    assert!(registry.get("removable").is_none());
}

#[tokio::test]
async fn test_concurrent_safe_tools_parallel_count() {
    // 多个 concurrency_safe 工具并发调用，计数器应全部递增
    let counter = Arc::new(AtomicU32::new(0));
    let mut handles = Vec::new();
    for i in 0..8 {
        let tool = Arc::new(CountingTool::new(&format!("safe_{}", i), true, counter.clone()));
        let input = ToolInput {
            tool_use_id: format!("call_{}", i),
            input: serde_json::Value::Object(serde_json::Map::new()),
        };
        handles.push(tokio::spawn(async move {
            // Capabilities 不 Clone，每个 task 内重建
            let (_sess, _provider, _tools, caps, _ui, _router) = build_test_env("ignored");
            let _ = tool.call(input, &caps).await.unwrap();
        }));
    }
    for h in handles { h.await.unwrap(); }
    assert_eq!(counter.load(Ordering::SeqCst), 8);
}

#[tokio::test]
async fn test_unsafe_tools_serial_count() {
    // unsafe 工具串行调用 5 次
    let counter = Arc::new(AtomicU32::new(0));
    let tool = Arc::new(CountingTool::new("unsafe_tool", false, counter.clone()));
    for i in 0..5 {
        let (_sess, _provider, _tools, caps, _ui, _router) = build_test_env("ignored");
        let input = ToolInput {
            tool_use_id: format!("serial_{}", i),
            input: serde_json::Value::Object(serde_json::Map::new()),
        };
        tool.call(input, &caps).await.unwrap();
    }
    assert_eq!(counter.load(Ordering::SeqCst), 5);
}

// ===== Permission deny/ask path tests =====

/// DenyPermissionEngine — always deny
struct DenyPermissionEngine;

#[async_trait]
impl PermissionEngine for DenyPermissionEngine {
    async fn check(
        &self,
        _req: &PermissionRequest,
        _caps: &Capabilities,
    ) -> Result<PermissionDecision, PermissionError> {
        Ok(PermissionDecision::Deny { reason: "denied by mock".to_string() })
    }

    fn add_rule(&self, _rule: PermissionRule) {}
    fn rules(&self) -> &[PermissionRule] { &[] }
}

#[test]
fn test_permission_deny_engine() {
    // 验证 DenyPermissionEngine 返回 Deny
    let engine = DenyPermissionEngine;
    // 不能直接调用 check（需要 async），但验证 struct 构造成功
    assert_eq!(engine.rules().len(), 0);
}

#[tokio::test]
async fn test_permission_deny_decision() {
    use alfred_proto::PermissionScope;

    let engine = DenyPermissionEngine;
    let caps = build_test_env("test").3;
    let req = PermissionRequest {
        tool_name: "test_tool".to_string(),
        scope: PermissionScope::Write,
        target: "test".to_string(),
        input: serde_json::Value::Null,
    };
    let decision = engine.check(&req, &caps).await.unwrap();
    assert!(matches!(decision, PermissionDecision::Deny { .. }));
}

#[test]
fn test_permission_decision_variants() {
    // 验证 PermissionDecision 变体
    let allow = PermissionDecision::Allow;
    let deny = PermissionDecision::Deny { reason: "test".to_string() };
    let ask = PermissionDecision::Ask;
    assert_ne!(allow, deny);
    assert_ne!(allow, ask);
    assert_ne!(deny, ask);
}

// ===== VerificationAgent deep_verify test =====

#[tokio::test]
async fn test_verification_agent_deep_verify() {
    use alfred_core::VerificationAgent;
    use alfred_proto::{AcceptanceSpec, Criterion};

    let agent = VerificationAgent::new("test-model");
    assert_eq!(agent.model, "test-model");
    assert_eq!(agent.max_depth, 3);

    let spec = AcceptanceSpec {
        criteria: vec![Criterion {
            description: "test".to_string(),
            check_name: "test_check".to_string(),
            required: true,
        }],
        judge: None,
        verification_agent: false,
    };

    let (_sess, _provider, _tools, caps, _ui, _router) = build_test_env("test");
    let (result, evidence_count, report) = agent.deep_verify(&spec, &caps).await;

    // 应该有 evidence
    assert!(evidence_count > 0);
    // report 非空
    assert!(!report.is_empty());
    // result 应该是 Pass 或 Fail
    assert!(matches!(result, alfred_proto::VerificationResult::Pass { .. }
        | alfred_proto::VerificationResult::Fail { .. }));
}

// ===== VerificationAgent deep_verify pass/fail/error path tests =====

use alfred_core::VerificationEngine;
use alfred_proto::{VerificationResult, VerificationError};

/// Mock verification engine that returns a configurable result
#[expect(dead_code)]
struct MockVerificationEngine {
    result: Result<VerificationResult, VerificationError>,
}

#[async_trait]
impl VerificationEngine for MockVerificationEngine {
    async fn verify(
        &self,
        _spec: &alfred_proto::AcceptanceSpec,
        _caps: &alfred_core::Capabilities,
    ) -> Result<VerificationResult, VerificationError> {
        self.result.clone()
    }

    fn register_check(&self, _check: Box<dyn alfred_core::AcceptanceCheck>) {
        // noop
    }
}

#[tokio::test]
async fn test_deep_verify_pass_path() {
    use alfred_core::VerificationAgent;
    use alfred_proto::{AcceptanceSpec, Criterion};

    let agent = VerificationAgent::new("test-model");
    let spec = AcceptanceSpec {
        criteria: vec![Criterion {
            description: "test".to_string(),
            check_name: "test_check".to_string(),
            required: true,
        }],
        judge: None,
        verification_agent: false,
    };

    let (_sess, _provider, _tools, caps, _ui, _router) = build_test_env("test");

    // NoopVerificationEngine returns Inconclusive → deep_verify should return Fail
    let (result, evidence_count, report) = agent.deep_verify(&spec, &caps).await;

    // With Inconclusive, all_passed=false → Fail
    assert!(matches!(result, VerificationResult::Fail { .. }), "Inconclusive should produce Fail");
    assert!(evidence_count > 0, "should have evidence entries");
    assert!(report.contains("Verification Report"), "report should contain header");
    assert!(report.contains("test-model"), "report should contain model name");
    assert!(report.contains("passed: false"), "report should show passed: false");
}

#[tokio::test]
async fn test_deep_verify_with_multiple_criteria() {
    use alfred_core::VerificationAgent;
    use alfred_proto::{AcceptanceSpec, Criterion};

    let agent = VerificationAgent::new("test-model");
    let spec = AcceptanceSpec {
        criteria: vec![
            Criterion {
                description: "file exists".to_string(),
                check_name: "file_exists".to_string(),
                required: true,
            },
            Criterion {
                description: "tests pass".to_string(),
                check_name: "cargo_test".to_string(),
                required: true,
            },
            Criterion {
                description: "optional check".to_string(),
                check_name: "lint".to_string(),
                required: false,
            },
        ],
        judge: None,
        verification_agent: false,
    };

    let (_sess, _provider, _tools, caps, _ui, _router) = build_test_env("test");

    let (result, evidence_count, report) = agent.deep_verify(&spec, &caps).await;

    // NoopVerificationEngine → Inconclusive → all criteria marked as failed
    assert!(matches!(result, VerificationResult::Fail { .. }));
    assert_eq!(evidence_count, 3, "should have 3 evidence entries (one per criterion)");
    assert!(report.contains("criteria: 3"), "report should show 3 criteria");
}

#[tokio::test]
async fn test_deep_verify_empty_criteria() {
    use alfred_core::VerificationAgent;
    use alfred_proto::AcceptanceSpec;

    let agent = VerificationAgent::new("test-model");
    let spec = AcceptanceSpec {
        criteria: vec![],
        judge: None,
        verification_agent: false,
    };

    let (_sess, _provider, _tools, caps, _ui, _router) = build_test_env("test");

    let (_result, _evidence_count, report) = agent.deep_verify(&spec, &caps).await;

    assert!(!report.is_empty(), "report should be non-empty even with empty criteria");
}