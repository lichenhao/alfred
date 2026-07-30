//! 集成测试 harness — 真实组件 + ScriptedProvider
//!
//! 使用真实 LocalFs/LocalShell/InMemoryMemoryEngine/PerceptionEngine/SqliteEventLog，
//! 配合 ScriptedProvider 驱动完整 AgentLoop。

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use parking_lot::RwLock;
use tokio_util::sync::CancellationToken;

use alfred_core::{
    AccessMode, AgentLoop, Capabilities, CommandSpec, ConfigSource, Conversation, ExecutionEnv,
    FileSystem, FileMetadata, FsError, InjectionChannels, LoopOptions, MemoryEngine,
    NullEventSink, PermissionEngine, Platform, PromptRegistry, SandboxEngine, SandboxProfile,
    Session, SessionHandle, SessionMode, Shell, ShellError, ShellKind, ShellOpts, ShellOutput,
    ToolRegistry, register_default_sections,
};
use alfred_proto::{
    AgentEvent, CancelReason, ContentBlock, Credential, DagId, Message, PermissionAction,
    PermissionDecision, PermissionError, PermissionRequest, PermissionResponse, ProviderRequest,
    Role, SandboxError, SessionConfig, SessionError, SessionId, Usage,
};

use crate::scripted_provider::{ScriptedProvider, ScriptedTurn, LoggedRequest};

// ═══════════════════════════════════════════════════════════════
// Real LocalFs — 真实文件系统（工作目录限定）
// ═══════════════════════════════════════════════════════════════

pub struct RealFs {
    root: PathBuf,
}

impl RealFs {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
}

#[async_trait]
impl FileSystem for RealFs {
    async fn read(&self, path: &Path) -> Result<Vec<u8>, FsError> {
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        std::fs::read(&full).map_err(|e| FsError::Io(format!("{}: {}", full.display(), e)))
    }
    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), FsError> {
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::write(&full, data).map_err(|e| FsError::Io(format!("{}: {}", full.display(), e)))
    }
    async fn list(&self, dir: &Path, pattern: &str) -> Result<Vec<PathBuf>, FsError> {
        let full = if dir.is_absolute() {
            dir.to_path_buf()
        } else {
            self.root.join(dir)
        };
        let mut result = vec![];
        if pattern.contains("**") {
            // 递归 glob：将 **/*.rs 转换为递归遍历 + 后缀匹配
            let suffix = pattern.rsplit('.').next().unwrap_or("");
            let ext = if suffix.is_empty() || suffix == "*" { None } else { Some(format!(".{}", suffix)) };
            fn walk(dir: &Path, ext: &Option<String>, result: &mut Vec<PathBuf>) {
                if let Ok(entries) = std::fs::read_dir(dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_dir() {
                            walk(&path, ext, result);
                        } else if let Some(ext) = ext {
                            if path.extension().map(|e| format!(".{}", e.to_string_lossy())).as_deref() == Some(ext.as_str()) {
                                result.push(path);
                            }
                        } else {
                            result.push(path);
                        }
                    }
                }
            }
            walk(&full, &ext, &mut result);
        } else if let Ok(entries) = std::fs::read_dir(&full) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if pattern == "*" || pattern == "**/*" {
                    result.push(entry.path());
                } else if let Some(ext) = pattern.strip_prefix("*.") {
                    if name.ends_with(&format!(".{}", ext)) {
                        result.push(entry.path());
                    }
                } else if name.contains(pattern) {
                    result.push(entry.path());
                }
            }
        }
        Ok(result)
    }
    async fn exists(&self, path: &Path) -> bool {
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        full.exists()
    }
    async fn metadata(&self, path: &Path) -> Result<FileMetadata, FsError> {
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let m = std::fs::metadata(&full).map_err(|e| FsError::Io(e.to_string()))?;
        Ok(FileMetadata {
            size: m.len(),
            is_dir: m.is_dir(),
            is_read_only: m.permissions().readonly(),
            modified: m.modified().ok().map(|t| chrono::DateTime::<chrono::Utc>::from(t)),
        })
    }
}

// ═══════════════════════════════════════════════════════════════
// Real LocalShell — 真实命令执行（tokio::process）
// ═══════════════════════════════════════════════════════════════

pub struct RealShell {
    cwd: PathBuf,
}

impl RealShell {
    pub fn new(cwd: PathBuf) -> Self {
        Self { cwd }
    }
}

#[async_trait]
impl Shell for RealShell {
    async fn execute(
        &self,
        cmd: &CommandSpec,
        _opts: &ShellOpts,
    ) -> Result<ShellOutput, ShellError> {
        let start = Instant::now();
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
        command.current_dir(&self.cwd);

        let output = command
            .output()
            .await
            .map_err(|e| ShellError::ExecutionFailed(format!("{}: {}", program, e)))?;

        Ok(ShellOutput {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            duration_ms: start.elapsed().as_millis() as u64,
        })
    }
    fn supported_shells(&self) -> &[ShellKind] {
        &[ShellKind::Bash]
    }
}

// ═══════════════════════════════════════════════════════════════
// RealExecEnv
// ═══════════════════════════════════════════════════════════════

pub struct RealExecEnv {
    cwd: PathBuf,
}

impl RealExecEnv {
    pub fn new(cwd: PathBuf) -> Self {
        Self { cwd }
    }
}

impl ExecutionEnv for RealExecEnv {
    fn cwd(&self) -> &Path {
        &self.cwd
    }
    fn env_vars(&self) -> &HashMap<String, String> {
        static EMPTY: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
        EMPTY.get_or_init(HashMap::new)
    }
    fn platform(&self) -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::MacOS
        } else {
            Platform::Linux
        }
    }
}

// ═══════════════════════════════════════════════════════════════
// AllowAll Permission + NoopSandbox
// ═══════════════════════════════════════════════════════════════

pub struct AllowAllPermission;
#[async_trait]
impl PermissionEngine for AllowAllPermission {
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

pub struct NoopSandbox;
#[async_trait]
impl SandboxEngine for NoopSandbox {
    async fn validate_path(&self, _p: &Path, _m: AccessMode) -> Result<(), SandboxError> {
        Ok(())
    }
    async fn validate_command(&self, _c: &CommandSpec) -> Result<(), SandboxError> {
        Ok(())
    }
    async fn validate_network(&self, _h: &str) -> Result<(), SandboxError> {
        Ok(())
    }
    fn platform_profile(&self) -> SandboxProfile {
        SandboxProfile::None
    }
}

// ═══════════════════════════════════════════════════════════════
// RealSessionHandle — 真实消息存储
// ═══════════════════════════════════════════════════════════════

pub struct RealSessionHandle {
    id: SessionId,
    messages: RwLock<Vec<Message>>,
    injection: InjectionChannels,
}

#[async_trait]
impl SessionHandle for RealSessionHandle {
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

pub fn real_session_handle(cwd: &Path) -> RealSessionHandle {
    let (_steer_tx, steer_rx) = tokio::sync::mpsc::channel(16);
    let (_fu_tx, fu_rx) = tokio::sync::mpsc::channel(16);
    let (_nt_tx, nt_rx) = tokio::sync::mpsc::channel(16);
    RealSessionHandle {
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
// ConfigSource
// ═══════════════════════════════════════════════════════════════

pub struct StaticConfig {
    model: String,
}

impl StaticConfig {
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_string(),
        }
    }
}

impl ConfigSource for StaticConfig {
    fn get(&self, key: &str) -> Option<serde_json::Value> {
        match key {
            "model" => Some(serde_json::Value::String(self.model.clone())),
            _ => None,
        }
    }
}

// ═══════════════════════════════════════════════════════════════
// CollectingUiSink — 收集事件 + 自动允许
// ═══════════════════════════════════════════════════════════════

pub struct CollectingUiSink {
    pub events: RwLock<Vec<AgentEvent>>,
}

impl CollectingUiSink {
    pub fn new() -> Self {
        Self {
            events: RwLock::new(vec![]),
        }
    }
    pub fn events_snapshot(&self) -> Vec<AgentEvent> {
        self.events.read().clone()
    }
    pub fn event_types(&self) -> Vec<String> {
        self.events
            .read()
            .iter()
            .map(|e| format!("{:?}", e).split('{').next().unwrap_or("?").to_string())
            .collect()
    }
}

#[async_trait]
impl alfred_core::UiSink for CollectingUiSink {
    async fn emit(&self, event: &AgentEvent) {
        self.events.write().push(event.clone());
    }
    async fn interact(&self, req: &alfred_proto::UiRequest) -> alfred_proto::UiResponse {
        match req {
            alfred_proto::UiRequest::PermissionAsk(_) => {
                alfred_proto::UiResponse::Permission(PermissionResponse {
                    action: PermissionAction::AllowOnce,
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
                reason: CancelReason::UserCancelled,
            },
        }
    }
}

// ═══════════════════════════════════════════════════════════════
// 集成测试环境构建器
// ═══════════════════════════════════════════════════════════════

pub struct IntegrationEnv {
    pub caps: Capabilities,
    pub tools: Arc<ToolRegistry>,
    pub prompts: Arc<PromptRegistry>,
    pub session: Arc<RwLock<Session>>,
    pub ui: Arc<CollectingUiSink>,
    pub event_log: Option<Arc<alfred_infra::SqliteEventLog>>,
    pub memory: Arc<dyn MemoryEngine>,
    pub workdir: PathBuf,
}

pub struct IntegrationBuilder {
    workdir: PathBuf,
    use_sqlite_memory: bool,
    use_sqlite_event_log: bool,
    register_tools: bool,
}

impl IntegrationBuilder {
    pub fn new(workdir: PathBuf) -> Self {
        Self {
            workdir,
            use_sqlite_memory: false,
            use_sqlite_event_log: false,
            register_tools: true,
        }
    }

    pub fn with_sqlite_memory(mut self) -> Self {
        self.use_sqlite_memory = true;
        self
    }

    pub fn with_event_log(mut self) -> Self {
        self.use_sqlite_event_log = true;
        self
    }

    pub fn without_tools(mut self) -> Self {
        self.register_tools = false;
        self
    }

    pub fn build(self) -> IntegrationEnv {
        std::fs::create_dir_all(&self.workdir).ok();

        let fs = Arc::new(RealFs::new(self.workdir.clone()));
        let shell = Arc::new(RealShell::new(self.workdir.clone()));
        let exec_env = Arc::new(RealExecEnv::new(self.workdir.clone()));
        let session_handle = Arc::new(real_session_handle(&self.workdir));
        let permission = Arc::new(AllowAllPermission);
        let sandbox = Arc::new(NoopSandbox);
        let config = Arc::new(StaticConfig::new("test-model"));

        // Memory
        let memory: Arc<dyn MemoryEngine> = if self.use_sqlite_memory {
            let db_path = self.workdir.join("memory.db");
            Arc::new(alfred_memory::SqliteMemoryEngine::open(&db_path).unwrap())
        } else {
            Arc::new(alfred_memory::InMemoryMemoryEngine::new())
        };

        // Perception
        let perception: Arc<dyn alfred_core::PerceptionEngine> =
            Arc::new(alfred_perception::FileBasedPerceptionEngine::new(&self.workdir));

        // Event log
        let event_log = if self.use_sqlite_event_log {
            let log = Arc::new(
                alfred_infra::SqliteEventLog::in_memory("integration-test".to_string()).unwrap(),
            );
            Some(log.clone())
        } else {
            None
        };
        let event_sink: Arc<dyn alfred_core::EventSink> = event_log
            .clone()
            .map(|l| l as Arc<dyn alfred_core::EventSink>)
            .unwrap_or_else(|| Arc::new(NullEventSink::new()));

        // Tools
        let tools = ToolRegistry::new();
        if self.register_tools {
            register_all_tools(&tools);
        }
        let tools = Arc::new(tools);

        // Prompts
        let prompts = PromptRegistry::new();
        register_default_sections(&prompts);
        let prompts = Arc::new(prompts);

        // Capabilities
        let caps = Capabilities {
            fs,
            shell,
            exec_env,
            session: session_handle,
            permission,
            sandbox,
            memory: memory.clone(),
            perception,
            verification: Arc::new(alfred_verification::DefaultVerificationEngine::new()),
            mcp: Arc::new(alfred_core::EmptyMcpRegistry),
            hooks: Arc::new(alfred_core::HookRegistry::new()),
            compactor: Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
            config,
            cancel: CancellationToken::new(),
            event_sink,
            ui_sink: Arc::new(alfred_core::NoopUiSink),
            provider: None,
        };

        // Session
        let session = Arc::new(RwLock::new(Session {
            id: SessionId::new(),
            conversation: Conversation::new(),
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
        }));

        let ui = Arc::new(CollectingUiSink::new());

        IntegrationEnv {
            caps,
            tools,
            prompts,
            session,
            ui,
            event_log,
            memory,
            workdir: self.workdir,
        }
    }
}

/// 注册全部内置工具
pub fn register_all_tools(registry: &ToolRegistry) {
    use alfred_tools::*;
    registry.register("Read", Arc::new(ReadTool::new()));
    registry.register("Write", Arc::new(WriteTool::new()));
    registry.register("Edit", Arc::new(EditTool::new()));
    registry.register("Glob", Arc::new(GlobTool::new()));
    registry.register("Grep", Arc::new(GrepTool::new()));
    registry.register("Bash", Arc::new(BashTool::new()));
    registry.register("Agent", Arc::new(AgentTool::new()));
    registry.register("Task", Arc::new(TaskTool::new()));
    registry.register("Skill", Arc::new(SkillTool::new()));
    registry.register("MemoryStore", Arc::new(MemoryStoreTool::new()));
    registry.register("AskUser", Arc::new(AskUserTool::new()));
}

/// 运行 AgentLoop 并收集全部事件
pub async fn run_agent_loop(
    env: &IntegrationEnv,
    provider: Arc<ScriptedProvider>,
    user_message: &str,
) -> Vec<AgentEvent> {
    // 注入 user 消息
    {
        let mut sess = env.session.write();
        sess.conversation.append(Message {
            role: Role::User,
            content: vec![ContentBlock::Text(user_message.to_string())],
            interrupted: false,
            metadata: None,
        });
    }

    // Model catalog + router
    use alfred_core::{ModelCatalog, ModelRouter};
    use alfred_proto::{
        ComplexityAssessor, ComplexityRouting, ModelCaps, ModelDesc, ModelTier, Pricing,
        RouterConfig, SubagentModelPolicy, ThinkingFormat, ThinkingLevel, ThinkingLevelMap,
        ThinkingSpec,
    };
    let catalog = Arc::new(ModelCatalog::new());
    catalog.register(ModelDesc {
        id: "test-model".to_string(),
        provider: "test".to_string(),
        display_name: "Test Model".to_string(),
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
            supports_tool_use: true,
            supports_cache_control: false,
            supports_parallel_tool_use: true,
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
            default_model: "test-model".to_string(),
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

    let opts = LoopOptions::with_defaults();

    let mut stream = AgentLoop::run_with_prompts(
        env.session.clone(),
        provider,
        env.tools.clone(),
        env.caps.clone_for_spawn(),
        env.ui.clone(),
        router,
        opts,
        env.prompts.clone(),
    );

    let mut events = Vec::new();
    use futures::StreamExt;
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
    events
}

/// 提取事件类型名称
pub fn event_type_name(event: &AgentEvent) -> &'static str {
    match event {
        AgentEvent::MessageStart { .. } => "MessageStart",
        AgentEvent::MessageDelta { .. } => "MessageDelta",
        AgentEvent::MessageStop => "MessageStop",
        AgentEvent::ToolCall { .. } => "ToolCall",
        AgentEvent::ToolResult { .. } => "ToolResult",
        AgentEvent::Usage { .. } => "Usage",
        AgentEvent::Done { .. } => "Done",
        AgentEvent::Error { .. } => "Error",
        AgentEvent::MemoryRecall { .. } => "MemoryRecall",
        AgentEvent::SteerInjected { .. } => "SteerInjected",
        AgentEvent::InterruptProcessed { .. } => "InterruptProcessed",
        AgentEvent::TaskStart { .. } => "TaskStart",
        AgentEvent::TaskDone { .. } => "TaskDone",
        _ => "Other",
    }
}

/// 提取全部事件类型序列
pub fn event_sequence(events: &[AgentEvent]) -> Vec<&'static str> {
    events.iter().map(event_type_name).collect()
}

/// 提取工具调用序列（tool_name, input）
pub fn tool_calls(events: &[AgentEvent]) -> Vec<(String, serde_json::Value)> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolCall(tc) => Some((tc.name.clone(), tc.input.clone())),
            _ => None,
        })
        .collect()
}

/// 提取工具结果序列
pub fn tool_results(events: &[AgentEvent]) -> Vec<(bool, String)> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolResult(r) => {
                let text = r
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text(t) => Some(t.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("");
                Some((r.is_error, text))
            }
            _ => None,
        })
        .collect()
}

/// 提取全部文本增量
pub fn full_text(events: &[AgentEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::MessageDelta { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}