//! AlfredBuilder — 链式构造 Alfred 引擎
//!
//! ```rust
//! use alfred_sdk::AlfredBuilder;
//!
//! let alfred = AlfredBuilder::new()
//!     .with_anthropic("sk-ant-...")
//!     .with_sqlite_session("sessions.db")
//!     .with_default_tools()
//!     .build();
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use tracing::info;

use alfred_core::{
    Capabilities, ConfigSource, FileSystem, Shell, ExecutionEnv,
    PermissionEngine, SandboxEngine, MemoryEngine, PerceptionEngine,
    VerificationEngine, McpRegistry, ToolRegistry,
    ModelCatalog, PromptRegistry,
};
use alfred_core::EmptyMcpRegistry;
/// Re-export SimpleCompactor from alfred-memory for convenience
pub use alfred_memory::SimpleCompactor;
use alfred_core::trace::NullEventSink;


/// Alfred SDK 配置
#[derive(Debug, Clone)]
pub struct AlfredConfig {
    pub model: String,
    pub max_iterations: u32,
    pub task_budget: u32,
    pub session_store_path: Option<PathBuf>,
}

impl Default for AlfredConfig {
    fn default() -> Self {
        Self {
            model: "claude-sonnet-4-20250514".to_string(),
            max_iterations: 50,
            task_budget: 1000,
            session_store_path: None,
        }
    }
}

/// Alfred 引擎实例
pub struct Alfred {
    pub caps: Capabilities,
    pub tools: Arc<ToolRegistry>,
    pub catalog: Arc<ModelCatalog>,
    pub prompts: Arc<PromptRegistry>,
    pub provider: Option<Arc<dyn alfred_core::Provider>>,
    pub config: AlfredConfig,
}

impl Alfred {
    /// 获取工具注册表
    pub fn tools(&self) -> &ToolRegistry {
        &self.tools
    }

    /// 获取模型目录
    pub fn catalog(&self) -> &ModelCatalog {
        &self.catalog
    }

    /// 获取配置
    pub fn config(&self) -> &AlfredConfig {
        &self.config
    }
}

/// AlfredBuilder — 链式构造器
pub struct AlfredBuilder {
    config: AlfredConfig,
    provider: Option<Arc<dyn alfred_core::Provider>>,
    fs: Option<Arc<dyn FileSystem>>,
    shell: Option<Arc<dyn Shell>>,
    exec_env: Option<Arc<dyn ExecutionEnv>>,
    permission: Option<Arc<dyn PermissionEngine>>,
    sandbox: Option<Arc<dyn SandboxEngine>>,
    session: Option<Arc<dyn alfred_core::SessionHandle>>,
    memory: Option<Arc<dyn MemoryEngine>>,
    perception: Option<Arc<dyn PerceptionEngine>>,
    verification: Option<Arc<dyn VerificationEngine>>,
    mcp: Option<Arc<dyn McpRegistry>>,
    tools: Option<Arc<ToolRegistry>>,
    catalog: Option<Arc<ModelCatalog>>,
    prompts: Option<Arc<PromptRegistry>>,
}

impl AlfredBuilder {
    pub fn new() -> Self {
        Self {
            config: AlfredConfig::default(),
            provider: None,
            fs: None,
            shell: None,
            exec_env: None,
            permission: None,
            sandbox: None,
            session: None,
            memory: None,
            perception: None,
            verification: None,
            mcp: None,
            tools: None,
            catalog: None,
            prompts: None,
        }
    }

    /// 设置模型
    pub fn with_model(mut self, model: &str) -> Self {
        self.config.model = model.to_string();
        self
    }

    /// 设置最大迭代次数
    pub fn with_max_iterations(mut self, max: u32) -> Self {
        self.config.max_iterations = max;
        self
    }

    /// 设置 task budget
    pub fn with_task_budget(mut self, budget: u32) -> Self {
        self.config.task_budget = budget;
        self
    }

    /// 使用 Anthropic provider（API key 通过 LoopOptions.credential 注入）
    pub fn with_anthropic(mut self, _api_key: &str) -> Self {
        self.provider = Some(Arc::new(alfred_infra::AnthropicProvider::new()));
        self
    }

    /// 使用自定义 provider
    pub fn with_provider(mut self, provider: Arc<dyn alfred_core::Provider>) -> Self {
        self.provider = Some(provider);
        self
    }

    /// 使用 SQLite session store
    pub fn with_sqlite_session(mut self, path: &str) -> Self {
        self.config.session_store_path = Some(PathBuf::from(path));
        // 实际创建在 build() 中（因为 open 是同步的但可能失败）
        self
    }

    /// 设置自定义 FileSystem
    pub fn with_filesystem(mut self, fs: Arc<dyn FileSystem>) -> Self {
        self.fs = Some(fs);
        self
    }

    /// 设置自定义 Shell
    pub fn with_shell(mut self, shell: Arc<dyn Shell>) -> Self {
        self.shell = Some(shell);
        self
    }

    /// 设置自定义 ExecutionEnv
    pub fn with_exec_env(mut self, env: Arc<dyn ExecutionEnv>) -> Self {
        self.exec_env = Some(env);
        self
    }

    /// 设置自定义 PermissionEngine
    pub fn with_permission(mut self, perm: Arc<dyn PermissionEngine>) -> Self {
        self.permission = Some(perm);
        self
    }

    /// 设置自定义 SandboxEngine
    pub fn with_sandbox(mut self, sandbox: Arc<dyn SandboxEngine>) -> Self {
        self.sandbox = Some(sandbox);
        self
    }

    /// 设置自定义 SessionHandle
    pub fn with_session(mut self, session: Arc<dyn alfred_core::SessionHandle>) -> Self {
        self.session = Some(session);
        self
    }

    /// 设置自定义 MemoryEngine
    pub fn with_memory(mut self, memory: Arc<dyn MemoryEngine>) -> Self {
        self.memory = Some(memory);
        self
    }

    /// 设置自定义 PerceptionEngine
    pub fn with_perception(mut self, perception: Arc<dyn PerceptionEngine>) -> Self {
        self.perception = Some(perception);
        self
    }

    /// 设置自定义 VerificationEngine
    pub fn with_verification(mut self, verification: Arc<dyn VerificationEngine>) -> Self {
        self.verification = Some(verification);
        self
    }

    /// 设置自定义 McpRegistry
    pub fn with_mcp(mut self, mcp: Arc<dyn McpRegistry>) -> Self {
        self.mcp = Some(mcp);
        self
    }

    /// 使用默认内置工具集
    pub fn with_default_tools(mut self) -> Self {
        let registry = ToolRegistry::new();
        // 注册内置工具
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
        registry.register("PlanGate", Arc::new(PlanGateTool::new()));
        registry.register("MemoryStore", Arc::new(MemoryStoreTool::new()));
        registry.register("Verify", Arc::new(VerifyTool::new()));
        registry.register("WebSearch", Arc::new(WebSearchTool::new()));
        registry.register("WebFetch", Arc::new(WebFetchTool::new()));
        registry.register("AskUser", Arc::new(AskUserTool::new()));
        self.tools = Some(Arc::new(registry));
        self
    }

    /// 设置自定义 ModelCatalog
    pub fn with_catalog(mut self, catalog: Arc<ModelCatalog>) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// 设置自定义 PromptRegistry
    pub fn with_prompts(mut self, prompts: Arc<PromptRegistry>) -> Self {
        self.prompts = Some(prompts);
        self
    }

    /// 构建 Alfred 引擎
    pub fn build(self) -> Result<Alfred, AlfredBuildError> {
        // 必须提供 fs/shell/exec_env/permission/sandbox/session（最小能力集）
        let fs = self.fs.ok_or(AlfredBuildError::MissingCapability("fs"))?;
        let shell = self.shell.ok_or(AlfredBuildError::MissingCapability("shell"))?;
        let exec_env = self.exec_env.ok_or(AlfredBuildError::MissingCapability("exec_env"))?;
        let permission = self.permission.ok_or(AlfredBuildError::MissingCapability("permission"))?;
        let sandbox = self.sandbox.ok_or(AlfredBuildError::MissingCapability("sandbox"))?;
        let session = self.session.ok_or(AlfredBuildError::MissingCapability("session"))?;

        // 可选能力——memory/mcp 用合理默认填充，perception/verification 必须显式注入
        let memory = self.memory.unwrap_or_else(|| Arc::new(alfred_memory::InMemoryMemoryEngine::new()) as Arc<dyn MemoryEngine>);
        let perception = self.perception.ok_or(AlfredBuildError::MissingCapability("perception"))?;
        let verification = self.verification.ok_or(AlfredBuildError::MissingCapability("verification"))?;
        let mcp = self.mcp.unwrap_or_else(|| Arc::new(EmptyMcpRegistry));

        let config_source = Arc::new(StaticConfigSource {
            model: self.config.model.clone(),
            max_iterations: self.config.max_iterations,
        });

        let caps = Capabilities::builder(
            fs,
            shell,
            exec_env,
            session,
            permission,
            sandbox,
            memory,
            perception,
            verification,
            mcp,
            Arc::new(SimpleCompactor::default()),
            config_source,
            Arc::new(NullEventSink::new()),
        );

        let tools = self.tools.unwrap_or_else(|| Arc::new(ToolRegistry::new()));
        let catalog = self.catalog.unwrap_or_else(|| Arc::new(ModelCatalog::new()));
        let prompts = self.prompts.unwrap_or_else(|| {
            // 注册内置默认 section（INTRO/ROLE/ACTIONS/OUTPUT_EFFICIENCY/ENV）
            let reg = PromptRegistry::new();
            alfred_core::register_default_sections(&reg);
            Arc::new(reg)
        });

        info!("Alfred engine built: model={}", self.config.model);

        Ok(Alfred {
            caps,
            tools,
            catalog,
            prompts,
            provider: self.provider,
            config: self.config,
        })
    }
}

impl Default for AlfredBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// 构建错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum AlfredBuildError {
    #[error("missing required capability: {0}")]
    MissingCapability(&'static str),
    #[error("provider error: {0}")]
    ProviderError(String),
}

/// 静态配置源（builder 默认）
struct StaticConfigSource {
    model: String,
    max_iterations: u32,
}

impl ConfigSource for StaticConfigSource {
    fn get(&self, key: &str) -> Option<serde_json::Value> {
        match key {
            "model" => Some(serde_json::Value::String(self.model.clone())),
            "max_iterations" => Some(serde_json::Value::Number(self.max_iterations.into())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alfred_core::{
        fs::FsError,
        shell::{ShellError, ShellKind, ShellOutput},
        sandbox::{AccessMode, CommandSpec, SandboxProfile},
        exec_env::Platform,
    };
    
    use alfred_proto::{SessionId, SessionMode, Message};
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use tokio_util::sync::CancellationToken;

    // ═══ Mock 实现 ═══

    struct MockFs;
    #[async_trait::async_trait]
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
        async fn exists(&self, _path: &Path) -> bool { true }
        async fn metadata(&self, _path: &Path) -> Result<alfred_core::FileMetadata, FsError> {
            Ok(alfred_core::FileMetadata {
                size: 0, is_dir: false, is_read_only: false, modified: None,
            })
        }
    }

    struct MockShell;
    #[async_trait::async_trait]
    impl Shell for MockShell {
        async fn execute(
            &self,
            _cmd: &CommandSpec,
            _opts: &alfred_core::ShellOpts,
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

    struct MockExecEnv;
    impl ExecutionEnv for MockExecEnv {
        fn cwd(&self) -> &Path { Path::new(".") }
        fn env_vars(&self) -> &HashMap<String, String> {
            static EMPTY: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
            EMPTY.get_or_init(HashMap::new)
        }
        fn platform(&self) -> Platform { Platform::Linux }
    }

    struct MockPermission;
    #[async_trait::async_trait]
    impl PermissionEngine for MockPermission {
        async fn check(
            &self,
            _req: &alfred_proto::PermissionRequest,
            _caps: &Capabilities,
        ) -> Result<alfred_proto::PermissionDecision, alfred_proto::PermissionError> {
            Ok(alfred_proto::PermissionDecision::Allow)
        }
        fn add_rule(&self, _rule: alfred_proto::PermissionRule) {}
        fn rules(&self) -> &[alfred_proto::PermissionRule] { &[] }
    }

    struct MockSandbox;
    #[async_trait::async_trait]
    impl SandboxEngine for MockSandbox {
        async fn validate_path(&self, _path: &Path, _mode: AccessMode) -> Result<(), alfred_proto::SandboxError> {
            Ok(())
        }
        async fn validate_command(&self, _cmd: &CommandSpec) -> Result<(), alfred_proto::SandboxError> {
            Ok(())
        }
        async fn validate_network(&self, _target: &str) -> Result<(), alfred_proto::SandboxError> {
            Ok(())
        }
        fn platform_profile(&self) -> SandboxProfile { SandboxProfile::None }
    }

    struct MockSessionHandle {
        id: SessionId,
        injection: alfred_core::InjectionChannels,
    }
    #[async_trait::async_trait]
    impl alfred_core::SessionHandle for MockSessionHandle {
        fn id(&self) -> &SessionId { &self.id }
        async fn append_message(&self, _msg: Message) -> Result<usize, alfred_proto::SessionError> {
            Ok(0)
        }
        async fn active_messages(&self) -> Result<Vec<Message>, alfred_proto::SessionError> {
            Ok(vec![])
        }
        async fn estimate_tokens(&self) -> Result<u32, alfred_proto::SessionError> {
            Ok(0)
        }
        fn mode(&self) -> SessionMode { SessionMode::Normal }
        async fn set_mode(&self, _mode: SessionMode) {}
        fn injection(&self) -> &alfred_core::InjectionChannels { &self.injection }
    }

    fn mock_session() -> MockSessionHandle {
        let (_steer_tx, steer_rx) = tokio::sync::mpsc::channel(1);
        let (_fu_tx, fu_rx) = tokio::sync::mpsc::channel(1);
        let (_nt_tx, nt_rx) = tokio::sync::mpsc::channel(1);
        MockSessionHandle {
            id: SessionId::new(),
            injection: alfred_core::InjectionChannels {
                steer: steer_rx,
                interrupt: CancellationToken::new(),
                follow_up: fu_rx,
                next_turn: nt_rx,
                mode: alfred_core::QueueMode::All,
                steer_propagation: alfred_core::SteerPropagation::None,
            },
        }
    }

    #[test]
    fn test_builder_default_config() {
        let builder = AlfredBuilder::new();
        assert_eq!(builder.config.model, "claude-sonnet-4-20250514");
        assert_eq!(builder.config.max_iterations, 50);
    }

    #[test]
    fn test_builder_chain() {
        let builder = AlfredBuilder::new()
            .with_model("opus")
            .with_max_iterations(100)
            .with_task_budget(500);

        assert_eq!(builder.config.model, "opus");
        assert_eq!(builder.config.max_iterations, 100);
        assert_eq!(builder.config.task_budget, 500);
    }

    #[test]
    fn test_build_missing_fs() {
        let result = AlfredBuilder::new().build();
        assert!(matches!(result, Err(AlfredBuildError::MissingCapability("fs"))));
    }

    #[test]
    fn test_build_missing_perception() {
        let result = AlfredBuilder::new()
            .with_filesystem(Arc::new(MockFs))
            .with_shell(Arc::new(MockShell))
            .with_exec_env(Arc::new(MockExecEnv))
            .with_session(Arc::new(mock_session()))
            .with_permission(Arc::new(MockPermission))
            .with_sandbox(Arc::new(MockSandbox))
            .build();
        assert!(matches!(result, Err(AlfredBuildError::MissingCapability("perception"))));
    }

    #[test]
    fn test_build_success() {
        let alfred = AlfredBuilder::new()
            .with_filesystem(Arc::new(MockFs))
            .with_shell(Arc::new(MockShell))
            .with_exec_env(Arc::new(MockExecEnv))
            .with_session(Arc::new(mock_session()))
            .with_permission(Arc::new(MockPermission))
            .with_sandbox(Arc::new(MockSandbox))
            .with_perception(Arc::new(alfred_perception::FileBasedPerceptionEngine::new(".")))
            .with_verification(Arc::new(alfred_verification::DefaultVerificationEngine::new()))
            .with_default_tools()
            .build()
            .unwrap();

        assert_eq!(alfred.config.model, "claude-sonnet-4-20250514");
        assert!(alfred.tools().get("Read").is_some());
        assert!(alfred.tools().get("Bash").is_some());
        assert!(alfred.tools().get("AskUser").is_some());
    }

    #[test]
    fn test_build_with_custom_model() {
        let alfred = AlfredBuilder::new()
            .with_model("claude-opus-4-20250514")
            .with_filesystem(Arc::new(MockFs))
            .with_shell(Arc::new(MockShell))
            .with_exec_env(Arc::new(MockExecEnv))
            .with_session(Arc::new(mock_session()))
            .with_permission(Arc::new(MockPermission))
            .with_sandbox(Arc::new(MockSandbox))
            .with_perception(Arc::new(alfred_perception::FileBasedPerceptionEngine::new(".")))
            .with_verification(Arc::new(alfred_verification::DefaultVerificationEngine::new()))
            .build()
            .unwrap();

        assert_eq!(alfred.config.model, "claude-opus-4-20250514");
    }

    #[test]
    fn test_build_no_tools() {
        let alfred = AlfredBuilder::new()
            .with_filesystem(Arc::new(MockFs))
            .with_shell(Arc::new(MockShell))
            .with_exec_env(Arc::new(MockExecEnv))
            .with_session(Arc::new(mock_session()))
            .with_permission(Arc::new(MockPermission))
            .with_sandbox(Arc::new(MockSandbox))
            .with_perception(Arc::new(alfred_perception::FileBasedPerceptionEngine::new(".")))
            .with_verification(Arc::new(alfred_verification::DefaultVerificationEngine::new()))
            .build()
            .unwrap();

        // 没有注册工具
        assert!(alfred.tools().get("Read").is_none());
    }

    #[test]
    fn test_default_tools_count() {
        let alfred = AlfredBuilder::new()
            .with_filesystem(Arc::new(MockFs))
            .with_shell(Arc::new(MockShell))
            .with_exec_env(Arc::new(MockExecEnv))
            .with_session(Arc::new(mock_session()))
            .with_permission(Arc::new(MockPermission))
            .with_sandbox(Arc::new(MockSandbox))
            .with_perception(Arc::new(alfred_perception::FileBasedPerceptionEngine::new(".")))
            .with_verification(Arc::new(alfred_verification::DefaultVerificationEngine::new()))
            .with_default_tools()
            .build()
            .unwrap();

        let defs = alfred.tools().list();
        // 15 个内置工具
        assert_eq!(defs.len(), 15);
    }
}