//! Stream 相关类型 — 流式 chunk、停止原因、缓存断点

use serde::{Deserialize, Serialize};

use crate::usage::Usage;

/// 流式 chunk（Provider stream 产出）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum StreamChunk {
    TextDelta(String),
    ToolUseDelta {
        id: String,
        name: String,
        partial_json: String,
    },
    ToolUseComplete {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    UsageUpdate(Usage),
    Stop(StopReason),
}

/// 停止原因
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Stopped,
    Error(String),
}

/// 缓存断点（per-block cache 标记）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CacheBreakpoint {
    pub message_index: usize,
    pub block_index: Option<usize>,
}