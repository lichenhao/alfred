//! Capabilities — 能力包
//!
//! Capabilities 是传递给所有 trait 方法的上下文容器。
//! 使用 Noop 实现填充可选能力，保持字段类型不变。

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::compactor::Compactor;
use crate::exec_env::ExecutionEnv;
use crate::fs::FileSystem;
use crate::hook::HookRegistry;
use crate::mcp::McpRegistry;
use crate::memory::MemoryEngine;
use crate::perception::PerceptionEngine;
use crate::permission::{PermissionEngine, PermissionMode};
use crate::provider::Provider;
use crate::sandbox::SandboxEngine;
use crate::session::SessionHandle;
use crate::shell::Shell;
use crate::trace::EventSink;
use crate::ui::UiSink;
use crate::verification::VerificationEngine;

use alfred_proto::ThinkingLevel;

/// 能力包 — 传递给所有 trait 方法的上下文
pub struct Capabilities {
    pub fs: Arc<dyn FileSystem>,
    pub shell: Arc<dyn Shell>,
    pub exec_env: Arc<dyn ExecutionEnv>,
    pub session: Arc<dyn SessionHandle>,
    pub permission: Arc<dyn PermissionEngine>,
    pub sandbox: Arc<dyn SandboxEngine>,
    pub memory: Arc<dyn MemoryEngine>,
    pub perception: Arc<dyn PerceptionEngine>,
    pub verification: Arc<dyn VerificationEngine>,
    pub mcp: Arc<dyn McpRegistry>,
    pub hooks: Arc<HookRegistry>,
    pub compactor: Arc<dyn Compactor>,
    pub config: Arc<dyn ConfigSource>,
    pub cancel: CancellationToken,
    pub event_sink: Arc<dyn EventSink>,
    pub ui_sink: Arc<dyn UiSink>,
    pub provider: Option<Arc<dyn Provider>>,
}

impl Capabilities {
    /// 构建能力包——调用方必须注入全部 15 个能力实现
    ///
    /// 不再提供 Noop 默认填充——如果某能力确实不需要，
    /// 调用方应显式传入一个"什么都不做但诚实标注"的实现。
    pub fn builder(
        fs: Arc<dyn FileSystem>,
        shell: Arc<dyn Shell>,
        exec_env: Arc<dyn ExecutionEnv>,
        session: Arc<dyn SessionHandle>,
        permission: Arc<dyn PermissionEngine>,
        sandbox: Arc<dyn SandboxEngine>,
        memory: Arc<dyn MemoryEngine>,
        perception: Arc<dyn PerceptionEngine>,
        verification: Arc<dyn VerificationEngine>,
        mcp: Arc<dyn McpRegistry>,
        compactor: Arc<dyn Compactor>,
        config: Arc<dyn ConfigSource>,
        event_sink: Arc<dyn EventSink>,
    ) -> Self {
        Self {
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
            hooks: Arc::new(HookRegistry::new()),
            compactor,
            config,
            cancel: CancellationToken::new(),
            event_sink,
            ui_sink: Arc::new(crate::ui::NoopUiSink),
            provider: None,
        }
    }

    /// 替换 ui_sink
    pub fn with_ui_sink(mut self, sink: Arc<dyn UiSink>) -> Self {
        self.ui_sink = sink;
        self
    }

    /// 替换 event_sink（用于注入 SqliteEventLog 等）
    pub fn with_event_sink(mut self, sink: Arc<dyn EventSink>) -> Self {
        self.event_sink = sink;
        self
    }

    /// 克隆所有 Arc 字段重建 Capabilities（用于 tokio::spawn 跨线程）
    /// Capabilities 本身非 Clone（含 dyn Arc），但所有字段都是 Arc，可共享。
    pub fn clone_for_spawn(&self) -> Capabilities {
        Capabilities {
            fs: self.fs.clone(),
            shell: self.shell.clone(),
            exec_env: self.exec_env.clone(),
            session: self.session.clone(),
            permission: self.permission.clone(),
            sandbox: self.sandbox.clone(),
            memory: self.memory.clone(),
            perception: self.perception.clone(),
            verification: self.verification.clone(),
            mcp: self.mcp.clone(),
            hooks: self.hooks.clone(),
            compactor: self.compactor.clone(),
            config: self.config.clone(),
            cancel: self.cancel.clone(),
            event_sink: self.event_sink.clone(),
            ui_sink: self.ui_sink.clone(),
            provider: self.provider.clone(),
        }
    }

    /// 替换 provider（用于 Swarm agent 注入 LLM provider）
    pub fn with_provider(mut self, provider: Arc<dyn Provider>) -> Self {
        self.provider = Some(provider);
        self
    }
}

/// ConfigSource trait — 配置访问接口
pub trait ConfigSource: Send + Sync {
    fn get(&self, key: &str) -> Option<serde_json::Value>;
    fn get_string(&self, key: &str) -> Option<String> {
        self.get(key).and_then(|v| v.as_str().map(|s| s.to_string()))
    }
    fn get_u32(&self, key: &str) -> Option<u32> {
        self.get(key).and_then(|v| v.as_u64().map(|n| n as u32))
    }
    fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(|v| v.as_bool())
    }
}

/// 子代理规格
#[derive(Debug, Clone)]
pub struct SubagentSpec {
    pub work_dir: Option<std::path::PathBuf>,
    pub allow_shell: bool,
    pub tool_subset: Option<Vec<String>>,
    pub permission_mode: PermissionMode,
    pub max_depth: u32,
    pub model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
}