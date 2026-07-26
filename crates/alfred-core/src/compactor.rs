//! Compactor trait + compact strategy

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
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum CompactError {
    #[error("compact failed: {0}")]
    Failed(String),
    #[error("provider error during compact: {0}")]
    Provider(String),
}

/// SimpleCompactor — projection-style compact
pub struct SimpleCompactor {
    pub threshold: f64,
}

impl Default for SimpleCompactor {
    fn default() -> Self {
        Self { threshold: 0.8 }
    }
}

#[async_trait]
impl Compactor for SimpleCompactor {
    async fn should_compact(&self, conv: &Conversation, budget: &TokenBudget) -> bool {
        let active = conv.active_messages();
        if active.is_empty() {
            return false;
        }
        let chars: usize = active
            .iter()
            .map(|m| {
                let msg_chars: usize = m
                    .content
                    .iter()
                    .map(|c| match c {
                        alfred_proto::ContentBlock::Text(t) => t.len(),
                        alfred_proto::ContentBlock::ToolUse { input, .. } => {
                            input.to_string().len()
                        }
                        alfred_proto::ContentBlock::ToolResult { content, .. } => {
                            content
                                .iter()
                                .map(|c| match c {
                                    alfred_proto::ContentBlock::Text(t) => t.len(),
                                    _ => 8usize,
                                })
                                .sum::<usize>()
                        }
                        _ => 8usize,
                    })
                    .sum::<usize>();
                msg_chars
            })
            .sum::<usize>();
        let est_tokens = (chars as f64 / 4.0) as u64;
        let budget_tokens = budget.context_window as u64;
        if budget_tokens == 0 {
            return false;
        }
        est_tokens as f64 > budget_tokens as f64 * self.threshold
    }

    async fn compact(
        &self,
        conv: &mut Conversation,
        _caps: &Capabilities,
    ) -> Result<Usage, CompactError> {
        let active_len = conv.messages.len() - conv.boundary;
        if active_len < 4 {
            return Ok(Usage::zero());
        }

        let active_start = conv.boundary;
        let anchors_in_active: Vec<usize> = conv
            .task_anchors
            .iter()
            .filter(|&&idx| idx >= active_start)
            .copied()
            .collect();

        let new_boundary = if let Some(&oldest_anchor) = anchors_in_active.iter().min() {
            oldest_anchor
        } else {
            conv.boundary + active_len / 2
        };

        if new_boundary > conv.boundary && new_boundary < conv.messages.len() {
            conv.boundary = new_boundary;
        }

        Ok(Usage::zero())
    }

    fn preserves_task_anchors(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Conversation;
    use alfred_proto::{ContentBlock, Message, Role, TokenBudget};

    fn make_msg(text: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Text(text.to_string())],
            interrupted: false,
            metadata: None,
        }
    }

    #[tokio::test]
    async fn test_should_compact_below_threshold() {
        let compactor = SimpleCompactor::default();
        let conv = Conversation::new();
        let budget = TokenBudget {
            context_window: 1000,
            max_output_tokens: 1000,
            effective_limit: 1000,
            task_budget_remaining: 1000,
        };
        assert!(!compactor.should_compact(&conv, &budget).await);
    }

    #[tokio::test]
    async fn test_should_compact_above_threshold() {
        let compactor = SimpleCompactor::default();
        let mut conv = Conversation::new();
        conv.append(make_msg(&"x".repeat(5000)));
        let budget = TokenBudget {
            context_window: 1000,
            max_output_tokens: 1000,
            effective_limit: 1000,
            task_budget_remaining: 1000,
        };
        assert!(compactor.should_compact(&conv, &budget).await);
    }

    #[tokio::test]
    async fn test_should_compact_zero_budget() {
        let compactor = SimpleCompactor::default();
        let mut conv = Conversation::new();
        conv.append(make_msg("hello"));
        let budget = TokenBudget {
            context_window: 0,
            max_output_tokens: 0,
            effective_limit: 0,
            task_budget_remaining: 0,
        };
        assert!(!compactor.should_compact(&conv, &budget).await);
    }

    #[tokio::test]
    async fn test_should_compact_empty_messages() {
        let compactor = SimpleCompactor::default();
        let conv = Conversation::new();
        let budget = TokenBudget {
            context_window: 1000,
            max_output_tokens: 1000,
            effective_limit: 1000,
            task_budget_remaining: 1000,
        };
        assert!(!compactor.should_compact(&conv, &budget).await);
    }

    #[test]
    fn test_preserves_task_anchors() {
        let compactor = SimpleCompactor::default();
        assert!(compactor.preserves_task_anchors());
    }

    #[test]
    fn test_default_threshold() {
        let compactor = SimpleCompactor::default();
        assert!((compactor.threshold - 0.8).abs() < 0.001);
    }
}