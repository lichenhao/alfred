//! Compactor trait + compact 策略

use async_trait::async_trait;

use alfred_proto::{TokenBudget, Usage};

use crate::capability::Capabilities;
use crate::session::Conversation;

/// Compactor trait — 上下文压缩策略
#[async_trait]
pub trait Compactor: Send + Sync {
    /// 判断是否需要 compact
    async fn should_compact(&self, conv: &Conversation, budget: &TokenBudget) -> bool;

    /// 执行 compact（投影式：boundary 前进，不删原消息）
    async fn compact(
        &self,
        conv: &mut Conversation,
        caps: &Capabilities,
    ) -> Result<Usage, CompactError>;

    /// 是否保留 task anchors
    fn preserves_task_anchors(&self) -> bool;
}

/// Compact 错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum CompactError {
    #[error("compact failed: {0}")]
    Failed(String),
    #[error("provider error during compact: {0}")]
    Provider(String),
}