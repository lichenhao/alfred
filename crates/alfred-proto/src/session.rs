//! Session 相关纯数据类型
//!
//! 注意：Session 和 Conversation 含逻辑方法（append/active_messages/render_for_provider），
//! 属于 alfred-core。proto 只定义纯数据部分。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::model::ThinkingLevel;
use crate::verification::AcceptanceSpec;

/// 会话 ID（强类型 newtype）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    pub fn nil() -> Self {
        Self(String::new())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for SessionId {
    fn default() -> Self {
        Self::new()
    }
}

/// 会话元数据（列表视图）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionMeta {
    pub id: SessionId,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub mode: SessionModeSnapshot,
    pub message_count: usize,
    pub total_tokens: u64,
}

/// 会话模式快照（不含嵌套，用于 SessionMeta）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SessionModeSnapshot {
    Normal,
    Plan,
    Suspended,
}

/// 会话模式（完整版，含嵌套 prev_mode）
/// 注意：含 Box<SessionMode> 递归——属于 core 层逻辑类型。
/// proto 定义简化版供 SessionMeta 使用。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum SessionMode {
    Normal,
    Plan {
        prev_mode: Box<SessionMode>,
    },
    Suspended(SuspendInfo),
}

/// 挂起信息（跨进程恢复用）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SuspendInfo {
    pub session_id: SessionId,
    pub turn: u32,
    pub pending_request: Option<serde_json::Value>,
    pub partial_state: PartialState,
    pub timestamp: DateTime<Utc>,
}

/// 部分状态（已 yield 的数据量等诊断信息）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PartialState {
    pub yielded_count: usize,
    pub buffered_text: Option<String>,
}

/// 会话配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionConfig {
    pub model: Option<String>,
    pub fallback_model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub max_iterations: u32,
    pub max_continuations: u32,
    pub cost_budget_usd: Option<f64>,
    pub acceptance_spec: Option<AcceptanceSpec>,
}

/// 会话过滤器（列表查询用）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct SessionFilter {
    pub mode: Option<SessionModeSnapshot>,
    pub since: Option<DateTime<Utc>>,
    pub limit: Option<usize>,
}