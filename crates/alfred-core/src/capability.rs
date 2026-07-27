//! Capabilities — 能力包
//!
//! Capabilities 是传递给所有 trait 方法的上下文容器。
//! 使用 Noop 实现填充可选能力，保持字段类型不变。

use std::sync::Arc;

use parking_lot::RwLock;
use tokio_util::sync::CancellationToken;

use crate::compactor::Compactor;
use crate::exec_env::ExecutionEnv;
use crate::fs::FileSystem;
use crate::hook::HookRegistry;
use crate::mcp::{McpRegistry, NoopMcpRegistry};
use crate::memory::{MemoryEngine, NoopMemoryEngine};
use crate::perception::{NoopPerceptionEngine, PerceptionEngine};
use crate::permission::{PermissionEngine, PermissionMode};
use crate::sandbox::SandboxEngine;
use crate::session::SessionHandle;
use crate::shell::Shell;
use crate::trace::{EventSink, NoopEventSink};
use crate::ui::UiSink;
use crate::verification::{NoopVerificationEngine, VerificationEngine};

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
}

impl Capabilities {
    /// 最小能力集（Noop 填充可选能力）
    pub fn minimal(
        fs: Arc<dyn FileSystem>,
        shell: Arc<dyn Shell>,
        exec_env: Arc<dyn ExecutionEnv>,
        session: Arc<dyn SessionHandle>,
        permission: Arc<dyn PermissionEngine>,
        sandbox: Arc<dyn SandboxEngine>,
        config: Arc<dyn ConfigSource>,
    ) -> Self {
        Self {
            fs,
            shell,
            exec_env,
            session,
            permission,
            sandbox,
            memory: Arc::new(NoopMemoryEngine),
            perception: Arc::new(NoopPerceptionEngine),
            verification: Arc::new(NoopVerificationEngine),
            mcp: Arc::new(NoopMcpRegistry),
            hooks: Arc::new(HookRegistry::new()),
            compactor: Arc::new(NoopCompactor),
            config,
            cancel: CancellationToken::new(),
            event_sink: Arc::new(NoopEventSink::new()),
        }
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
        }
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

/// Noop Compactor
pub struct NoopCompactor;

#[async_trait::async_trait]
impl Compactor for NoopCompactor {
    async fn should_compact(
        &self,
        _conv: &crate::session::Conversation,
        _budget: &alfred_proto::TokenBudget,
    ) -> bool {
        false
    }

    async fn compact(
        &self,
        _conv: &mut crate::session::Conversation,
        _caps: &Capabilities,
    ) -> Result<alfred_proto::Usage, crate::compactor::CompactError> {
        Ok(alfred_proto::Usage::zero())
    }

    fn preserves_task_anchors(&self) -> bool {
        true
    }
}