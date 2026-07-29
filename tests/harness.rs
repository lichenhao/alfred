//! 黑盒测试 harness — 共享 mock 实现 + 构造函数
//!
//! 基于 alfred-sdk 的 AlfredBuilder 构建完整引擎，
//! 用 mock FS/Shell/Permission/Sandbox 避免真实 IO。

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use tokio_util::sync::CancellationToken;

use alfred_core::{
    AccessMode, Capabilities, CommandSpec, ConfigSource, ExecutionEnv, FileSystem, FileMetadata,
    FsError, InjectionChannels, LoopOptions, NullEventSink, PermissionEngine,
    Platform, PromptConfig, PromptCtx, PromptRegistry, SandboxEngine, SandboxProfile, Session,
    SessionHandle, SessionMode, Shell, ShellError, ShellKind, ShellOpts, ShellOutput,
    register_default_sections,
};
use alfred_proto::{
    Message, PermissionDecision,
    PermissionError, ProviderCaps, ProviderError,
    ProviderRequest, PermissionRequest, SandboxError, SessionConfig, SessionError, SessionId, StreamChunk, StopReason,
    Usage,
};

// ═══════════════════════════════════════════════════════════════
// Mock FileSystem
// ═══════════════════════════════════════════════════════════════

pub struct MockFs;
#[async_trait]
impl FileSystem for MockFs {
    async fn read(&self, _path: &Path) -> Result<Vec<u8>, FsError> {
        Ok(b"mock content".to_vec())
    }
    async fn write(&self, _path: &Path, _data: &[u8]) -> Result<(), FsError> {
        Ok(())
    }
    async fn list(&self, _dir: &Path, _pattern: &str) -> Result<Vec<PathBuf>, FsError> {
        Ok(vec![])
    }
    async fn exists(&self, _path: &Path) -> bool {
        true
    }
    async fn metadata(&self, _path: &Path) -> Result<FileMetadata, FsError> {
        Ok(FileMetadata {
            size: 0,
            is_dir: false,
            is_read_only: false,
            modified: None,
        })
    }
}

// ═══════════════════════════════════════════════════════════════
// Mock Shell
// ═══════════════════════════════════════════════════════════════

pub struct MockShell;
#[async_trait]
impl Shell for MockShell {
    async fn execute(
        &self,
        _cmd: &CommandSpec,
        _opts: &ShellOpts,
    ) -> Result<ShellOutput, ShellError> {
        Ok(ShellOutput {
            exit_code: 0,
            stdout: "mock".to_string(),
            stderr: String::new(),
            duration_ms: 1,
        })
    }
    fn supported_shells(&self) -> &[ShellKind] {
        &[ShellKind::Bash]
    }
}

// ═══════════════════════════════════════════════════════════════
// Mock ExecutionEnv
// ═══════════════════════════════════════════════════════════════

pub struct MockExecEnv;
impl ExecutionEnv for MockExecEnv {
    fn cwd(&self) -> &Path {
        Path::new(".")
    }
    fn env_vars(&self) -> &HashMap<String, String> {
        static EMPTY: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
        EMPTY.get_or_init(HashMap::new)
    }
    fn platform(&self) -> Platform {
        Platform::Linux
    }
}

// ═══════════════════════════════════════════════════════════════
// Mock PermissionEngine
// ═══════════════════════════════════════════════════════════════

pub struct MockPermission;
#[async_trait]
impl PermissionEngine for MockPermission {
    async fn check(
        &self,
        _req: &PermissionRequest,
        _caps: &Capabilities,
    ) -> Result<PermissionDecision, PermissionError> {
        Ok(PermissionDecision::Allow)
    }
    fn add_rule(&self, _rule: alfred_proto::PermissionRule) {}
    fn rules(&self) -> &[alfred_proto::PermissionRule] {
        &[]
    }
}

// ═══════════════════════════════════════════════════════════════
// Mock SandboxEngine
// ═══════════════════════════════════════════════════════════════

pub struct MockSandbox;
#[async_trait]
impl SandboxEngine for MockSandbox {
    async fn validate_path(&self, _path: &Path, _mode: AccessMode) -> Result<(), SandboxError> {
        Ok(())
    }
    async fn validate_command(&self, _cmd: &CommandSpec) -> Result<(), SandboxError> {
        Ok(())
    }
    async fn validate_network(&self, _target: &str) -> Result<(), SandboxError> {
        Ok(())
    }
    fn platform_profile(&self) -> SandboxProfile {
        SandboxProfile::None
    }
}

// ═══════════════════════════════════════════════════════════════
// Mock SessionHandle
// ═══════════════════════════════════════════════════════════════

pub struct MockSessionHandle {
    id: SessionId,
    messages: RwLock<Vec<Message>>,
    injection: InjectionChannels,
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
    fn injection(&self) -> &InjectionChannels {
        &self.injection
    }
}

pub fn mock_session_handle() -> MockSessionHandle {
    let (_steer_tx, steer_rx) = tokio::sync::mpsc::channel(1);
    let (_fu_tx, fu_rx) = tokio::sync::mpsc::channel(1);
    let (_nt_tx, nt_rx) = tokio::sync::mpsc::channel(1);
    MockSessionHandle {
        id: SessionId::new(),
        messages: RwLock::new(vec![]),
        injection: InjectionChannels {
            steer: steer_rx,
            interrupt: CancellationToken::new(),
            follow_up: fu_rx,
            next_turn: nt_rx,
            mode: alfred_core::QueueMode::All,
            steer_propagation: alfred_core::SteerPropagation::None,
        },
    }
}

// ═══════════════════════════════════════════════════════════════
// Mock ConfigSource
// ═══════════════════════════════════════════════════════════════

pub struct MockConfigSource;
impl ConfigSource for MockConfigSource {
    fn get(&self, _key: &str) -> Option<serde_json::Value> {
        None
    }
}

// ═══════════════════════════════════════════════════════════════
// Mock Provider（用于 LLM Judge / AgentLoop 测试）
// ═══════════════════════════════════════════════════════════════

pub struct MockProvider {
    pub response_text: String,
}

impl MockProvider {
    pub fn new(text: &str) -> Self {
        Self {
            response_text: text.to_string(),
        }
    }
}

#[async_trait]
impl alfred_core::Provider for MockProvider {
    async fn stream(
        &self,
        _req: &ProviderRequest,
        _ctx: &alfred_core::ProviderCtx,
    ) -> Result<alfred_core::ProviderStream, ProviderError> {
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
            max_context_tokens: 8192,
            max_output_tokens: 1024,
        }
    }

    fn models(&self) -> &[alfred_proto::ModelDesc] {
        &[]
    }
}

// ═══════════════════════════════════════════════════════════════
// 构造函数
// ═══════════════════════════════════════════════════════════════

/// 构建测试用 Capabilities（全部 mock，真实 in-memory 可选能力）
pub fn build_test_caps() -> Capabilities {
    let session = Arc::new(mock_session_handle());
    Capabilities::builder(
        Arc::new(MockFs),
        Arc::new(MockShell),
        Arc::new(MockExecEnv),
        session,
        Arc::new(MockPermission),
        Arc::new(MockSandbox),
        Arc::new(alfred_memory::InMemoryMemoryEngine::new()) as Arc<dyn alfred_core::MemoryEngine>,
        Arc::new(alfred_core::NoopPerceptionEngine),
        Arc::new(alfred_core::NoopVerificationEngine),
        Arc::new(alfred_core::EmptyMcpRegistry),
        Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
        Arc::new(MockConfigSource),
        Arc::new(NullEventSink::new()),
    )
}

/// 构建测试用 PromptRegistry（注册全部默认 section）
pub fn build_test_prompts() -> Arc<PromptRegistry> {
    let reg = PromptRegistry::new();
    register_default_sections(&reg);
    Arc::new(reg)
}

/// 构建测试用 Session（直接结构体构造）
pub fn build_test_session() -> Session {
    Session {
        id: SessionId::new(),
        conversation: alfred_core::Conversation::new(),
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
        injection: InjectionChannels {
            steer: tokio::sync::mpsc::channel(1).1,
            interrupt: CancellationToken::new(),
            follow_up: tokio::sync::mpsc::channel(1).1,
            next_turn: tokio::sync::mpsc::channel(1).1,
            mode: alfred_core::QueueMode::All,
            steer_propagation: alfred_core::SteerPropagation::None,
        },
        boundary: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }
}

/// 默认 LoopOptions
pub fn default_loop_opts() -> LoopOptions {
    LoopOptions::with_defaults()
}

/// 渲染系统提示词（辅助）
pub fn render_prompts(
    prompts: &PromptRegistry,
    session: &Session,
    caps: &Capabilities,
) -> String {
    let ctx = PromptCtx {
        session,
        caps,
        opts: &default_loop_opts(),
    };
    prompts.render(&ctx, &PromptConfig::default())
}