//! Compactor trait + compact strategy
//!
//! alfred-core 仅定义 Compactor trait + CompactError。
//! 具体实现（SimpleCompactor 等）在 alfred-memory crate。

use async_trait::async_trait;

use alfred_proto::{TokenBudget, Usage};

use crate::capability::Capabilities;
use crate::session::Conversation;

/// Compactor trait
#[async_trait]
pub trait Compactor: Send + Sync {
    async fn should_compact(&self, conv: &Conversation, budget: &TokenBudget) -> bool;

    async fn compact(
        &self,
        conv: &mut Conversation,
        caps: &Capabilities,
    ) -> Result<Usage, CompactError>;

    fn preserves_task_anchors(&self) -> bool;

    /// 重置 compact 级别到初始状态（每次 run 开始时调用）
    /// 默认空实现——仅多级 compactor 需要覆盖
    fn reset_compact_level(&self) {}
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum CompactError {
    #[error("compact failed: {0}")]
    Failed(String),
    #[error("provider error during compact: {0}")]
    Provider(String),
}
