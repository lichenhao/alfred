//! MemoryConsolidator — 跨 session 记忆整合
//!
//! 借鉴 ARCHITECTURE.md §10.2 MemoryConsolidator：
//! 触发：时间 ≥ 24h 且 sessions ≥ 5（可配置）
//!   → 回顾多 session MemoryEntry
//!   → 整合：合并重复、修剪过时、提炼通用知识/规范
//!   → kg_upsert（supersedes 边标记旧实体过时）
//!
//! 当前实现为启发式整合（合并相同 content hash 的条目），
//! LLM 驱动的深度整合在后续版本实现。

use std::sync::Arc;
use alfred_core::MemoryEngine;
use alfred_proto::{MemoryEntry, MemoryLevel, RecallScope};

/// Consolidator 配置
#[derive(Debug, Clone)]
pub struct ConsolidatorConfig {
    /// 触发间隔（小时）
    pub interval_hours: u64,
    /// 最小 session 数
    pub min_sessions: usize,
}

impl Default for ConsolidatorConfig {
    fn default() -> Self {
        Self {
            interval_hours: 24,
            min_sessions: 5,
        }
    }
}

/// 执行一轮记忆整合
///
/// 启发式策略：
/// 1. 召回全部记忆条目
/// 2. 按 content 前缀分组，合并近似条目
/// 3. 低 confidence + 旧条目修剪
/// 4. 将高频 pattern 提升为 Project 级别
pub async fn consolidate(
    memory: &Arc<dyn MemoryEngine>,
    config: &ConsolidatorConfig,
) -> Result<usize, alfred_proto::MemoryError> {
    let scope = RecallScope {
        min_score: 0.0,
        decay_factor: 1.0,
        max_results: 1000,
        max_level: None,
    };

    // 召回全部记忆
    let entries = memory.recall_auto("decision pattern pitfall error approach", &scope).await?;

    if entries.len() < config.min_sessions {
        tracing::debug!(
            entries = entries.len(),
            min_sessions = config.min_sessions,
            "consolidator: not enough entries, skipping"
        );
        return Ok(0);
    }

    // 按内容前缀（前 80 字符）分组，识别重复
    let mut groups: std::collections::HashMap<String, Vec<MemoryEntry>> =
        std::collections::HashMap::new();
    for entry in entries {
        let prefix = entry.content.chars().take(80).collect::<String>();
        groups.entry(prefix).or_default().push(entry);
    }

    let mut consolidated = 0usize;
    for (_prefix, group) in &groups {
        if group.len() > 1 {
            // 合并：保留 confidence 最高的条目
            let best = group.iter().max_by(|a, b| {
                a.confidence.partial_cmp(&b.confidence).unwrap_or(std::cmp::Ordering::Equal)
            });

            if let Some(best_entry) = best {
                // 高频 pattern 提升为 Project 级别
                if group.len() >= 3 && best_entry.level == MemoryLevel::Session {
                    let promoted = MemoryEntry {
                        level: MemoryLevel::Project,
                        confidence: (best_entry.confidence + 0.1).min(1.0),
                        ..best_entry.clone()
                    };
                    memory.store_auto(promoted).await?;
                    consolidated += 1;
                }
            }
        }
    }

    tracing::info!(
        consolidated = consolidated,
        groups = groups.len(),
        "consolidator: completed consolidation pass"
    );
    Ok(consolidated)
}
