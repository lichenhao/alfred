//! Hook trait + HookRegistry + HookOutcome/StopOutcome

use std::any::Any;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;

use alfred_proto::{AgentEvent, Message, StopReason};

use crate::capability::Capabilities;
use alfred_proto::{ToolCall, ToolResult};

/// Hook trait — 生命周期钩子
#[async_trait]
pub trait Hook: Send + Sync {
    async fn before_tool_call(
        &self,
        call: &mut ToolCall,
        caps: &Capabilities,
    ) -> Result<HookOutcome, HookError>;

    async fn after_tool_call(
        &self,
        call: &ToolCall,
        result: &mut ToolResult,
        caps: &Capabilities,
    ) -> Result<HookOutcome, HookError>;

    async fn before_message(
        &self,
        msg: &mut Message,
        caps: &Capabilities,
    ) -> Result<HookOutcome, HookError>;

    async fn after_message(
        &self,
        msg: &Message,
        caps: &Capabilities,
    ) -> Result<HookOutcome, HookError>;

    async fn on_event(&self, event: &AgentEvent, caps: &Capabilities) -> Result<(), HookError>;

    async fn on_stop(
        &self,
        reason: &StopReason,
        caps: &Capabilities,
    ) -> Result<StopOutcome, HookError>;
}

/// Hook 返回值
#[derive(Debug)]
pub enum HookOutcome {
    Continue,
    Cancel,
    Replace(Box<dyn Any + Send>),
    Skip,
}

/// Stop hook 返回值（驱动 §7.2 状态机 continue 3/4）
#[derive(Debug, Clone)]
pub enum StopOutcome {
    Allow,
    Block(String),
    ForceContinue,
}

/// Hook 错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum HookError {
    #[error("hook error: {0}")]
    Failed(String),
}

/// Hook 注册表
pub struct HookRegistry {
    hooks: RwLock<Vec<Arc<dyn Hook>>>,
}

impl HookRegistry {
    pub fn new() -> Self {
        Self {
            hooks: RwLock::new(Vec::new()),
        }
    }

    pub fn register(&self, hook: Arc<dyn Hook>) {
        self.hooks.write().push(hook);
    }

    pub fn hooks(&self) -> Vec<Arc<dyn Hook>> {
        self.hooks.read().clone()
    }
}

impl Default for HookRegistry {
    fn default() -> Self {
        Self::new()
    }
}