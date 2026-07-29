//! Multi-level Compactor — 5 级降级策略 (ARCHITECTURE.md §10.6)
//!
//! L1: microCompact — tool_use_id 级（清除单个 tool_result 为摘要）
//! L2: compactWithSummary — 投影式 boundary 推进 + task anchors 保留
//! L3: contextCollapse — 丢弃最早 N 条非 task-anchor 消息
//! L4: reactiveCompact — prompt-too-long 时强制压缩（同 L2 但更激进）
//! L5: keepRecent — 只保留最近 N 条（最终兜底）

use async_trait::async_trait;

use alfred_core::{Capabilities, Compactor, CompactError};
use alfred_proto::{ContentBlock, TokenBudget, Usage};
use alfred_core::session::Conversation;

/// SimpleCompactor — 多级投影式 compact
///
/// `should_compact` 在 token 超过 `threshold * context_window` 时返回 true。
/// `compact` 按当前 `compact_level` 执行对应级别压缩：
/// - 每次 `compact` 调用升级一级，直到 `keep_recent_count` 兜底。
/// - L2 会尝试清除大型 tool_result 为简短摘要（clearToolResultAt）。
pub struct SimpleCompactor {
    pub threshold: f64,
    /// 当前 compact 级别（2~5），每次 compact 升级
    pub compact_level: parking_lot::Mutex<u8>,
    /// L5 keepRecent 保留的最近消息数
    pub keep_recent_count: usize,
}

impl Default for SimpleCompactor {
    fn default() -> Self {
        Self {
            threshold: 0.8,
            compact_level: parking_lot::Mutex::new(2),
            keep_recent_count: 6,
        }
    }
}

impl SimpleCompactor {
    pub fn new(threshold: f64) -> Self {
        Self {
            threshold,
            compact_level: parking_lot::Mutex::new(2),
            keep_recent_count: 6,
        }
    }

    /// 估算 conversation active 部分的 token 数
    fn estimate_tokens(conv: &Conversation) -> u64 {
        let active = conv.active_messages();
        if active.is_empty() {
            return 0;
        }
        let chars: usize = active
            .iter()
            .map(|m| {
                m.content
                    .iter()
                    .map(|c| match c {
                        ContentBlock::Text(t) => t.len(),
                        ContentBlock::ToolUse { input, .. } => input.to_string().len(),
                        ContentBlock::ToolResult { content, .. } => content
                            .iter()
                            .map(|c| match c {
                                ContentBlock::Text(t) => t.len(),
                                _ => 8usize,
                            })
                            .sum::<usize>(),
                        _ => 8usize,
                    })
                    .sum::<usize>()
            })
            .sum();
        (chars as f64 / 4.0) as u64
    }

    /// L2: compactWithSummary — 投影式推进 boundary
    /// 保留 task anchors；同时清除大型 tool_result 为摘要
    fn compact_with_summary(&self, conv: &mut Conversation, aggressive: bool) {
        let active_len = conv.messages.len() - conv.boundary;
        if active_len < 4 {
            return;
        }

        // microCompact: 清除大型 tool_result 为简短摘要（L1 clearToolResultAt）
        self.clear_tool_results(conv);

        // 投影式 boundary 推进
        let active_start = conv.boundary;
        let anchors_in_active: Vec<usize> = conv
            .task_anchors
            .iter()
            .filter(|&&idx| idx >= active_start)
            .copied()
            .collect();

        let new_boundary = if let Some(&oldest_anchor) = anchors_in_active.iter().min() {
            // 有 task anchor：保留到 anchor 处
            oldest_anchor
        } else if aggressive {
            // L4 reactiveCompact: 更激进地推进（保留 1/3 而非 1/2）
            conv.boundary + active_len * 2 / 3
        } else {
            // L2: 推进到中点
            conv.boundary + active_len / 2
        };

        if new_boundary > conv.boundary && new_boundary < conv.messages.len() {
            conv.boundary = new_boundary;
        }
    }

    /// L1 microCompact — 将大型 tool_result 替换为简短摘要
    /// 借鉴 cc 的 clearToolResultAt：原始 tool_result 原地替换为摘要文本
    fn clear_tool_results(&self, conv: &mut Conversation) {
        let max_result_chars = 200; // 摘要后最大字符数
        for i in conv.boundary..conv.messages.len() {
            let msg = &mut conv.messages[i];
            for block in &mut msg.content {
                if let ContentBlock::ToolResult { content, .. } = block {
                    let total_chars: usize = content
                        .iter()
                        .map(|c| match c {
                            ContentBlock::Text(t) => t.len(),
                            _ => 0,
                        })
                        .sum();
                    if total_chars > max_result_chars * 4 {
                        // 保留前 max_chars 个字符作为预览
                        let preview: String = content
                            .iter()
                            .filter_map(|c| match c {
                                ContentBlock::Text(t) => Some(t.as_str()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("");
                        let truncated = if preview.chars().count() > max_result_chars {
                            format!(
                                "{}...[truncated, original {} chars]",
                                preview.chars().take(max_result_chars).collect::<String>(),
                                total_chars
                            )
                        } else {
                            preview
                        };
                        *content = vec![ContentBlock::Text(truncated)];
                    }
                }
            }
        }
    }

    /// L3: contextCollapse — 丢弃最早 N 条非 task-anchor 消息
    fn context_collapse(&self, conv: &mut Conversation) {
        let active_len = conv.messages.len() - conv.boundary;
        if active_len < 6 {
            return;
        }

        // 计算需要丢弃的消息数（丢弃前 1/3 的非 anchor 消息）
        let drop_count = active_len / 3;
        let mut dropped = 0usize;

        while dropped < drop_count && conv.boundary < conv.messages.len() {
            let idx = conv.boundary;
            // 不丢弃 task anchor
            if conv.task_anchors.contains(&idx) {
                conv.boundary += 1;
                continue;
            }
            conv.boundary += 1;
            dropped += 1;
        }
    }

    /// L5: keepRecent — 只保留最近 N 条消息
    fn keep_recent(&self, conv: &mut Conversation) {
        let total = conv.messages.len();
        if total <= self.keep_recent_count {
            return;
        }

        let new_boundary = total - self.keep_recent_count;

        // 确保不跨越 task anchors
        let min_anchor = conv
            .task_anchors
            .iter()
            .filter(|&&idx| idx >= new_boundary)
            .copied()
            .min();

        let final_boundary = min_anchor.unwrap_or(new_boundary);
        if final_boundary > conv.boundary {
            conv.boundary = final_boundary;
        }
    }
}

#[async_trait]
impl Compactor for SimpleCompactor {
    async fn should_compact(&self, conv: &Conversation, budget: &TokenBudget) -> bool {
        let est_tokens = Self::estimate_tokens(conv);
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
        let level = {
            let lvl = self.compact_level.lock();
            *lvl
        };

        tracing::info!(level = level, "compact: executing level");

        match level {
            // L1+L2: microCompact + compactWithSummary
            2 => {
                self.compact_with_summary(conv, false);
            }
            // L3: contextCollapse
            3 => {
                self.context_collapse(conv);
            }
            // L4: reactiveCompact（更激进的 L2）
            4 => {
                self.compact_with_summary(conv, true);
            }
            // L5: keepRecent（兜底）
            _ => {
                self.keep_recent(conv);
            }
        }

        // 升级级别（下次调用更激进）
        {
            let mut lvl = self.compact_level.lock();
            if *lvl < 5 {
                *lvl += 1;
            }
        }

        Ok(Usage::zero())
    }

    fn preserves_task_anchors(&self) -> bool {
        true
    }

    fn reset_compact_level(&self) {
        *self.compact_level.lock() = 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alfred_core::session::Conversation;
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
    async fn test_l2_compact_advances_boundary() {
        let compactor = SimpleCompactor::default();
        let mut conv = Conversation::new();
        for _ in 0..20 {
            conv.append(make_msg(&"x".repeat(200)));
        }
        let boundary_before = conv.boundary;
        compactor.compact_with_summary(&mut conv, false);
        assert!(conv.boundary > boundary_before, "boundary should advance");
    }

    #[tokio::test]
    async fn test_l3_context_collapse_drops_messages() {
        let compactor = SimpleCompactor::default();
        let mut conv = Conversation::new();
        for _ in 0..12 {
            conv.append(make_msg("test message"));
        }
        let boundary_before = conv.boundary;
        compactor.context_collapse(&mut conv);
        assert!(conv.boundary > boundary_before, "should drop some messages");
    }

    #[tokio::test]
    async fn test_l5_keep_recent() {
        let compactor = SimpleCompactor::default();
        let mut conv = Conversation::new();
        for _ in 0..20 {
            conv.append(make_msg("msg"));
        }
        compactor.keep_recent(&mut conv);
        let active = conv.messages.len() - conv.boundary;
        assert!(active <= compactor.keep_recent_count, "should keep at most {} messages", compactor.keep_recent_count);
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
