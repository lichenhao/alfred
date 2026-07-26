//! Message, ContentBlock, Role — 对话消息的统一表示

use serde::{Deserialize, Serialize};

/// 对话消息
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
    #[serde(default)]
    pub interrupted: bool,
    pub metadata: Option<MessageMetadata>,
}

/// 消息内容块（多态）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ContentBlock {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    ToolResult {
        tool_use_id: String,
        content: Vec<ContentBlock>,
        is_error: bool,
    },
    Image {
        media_type: String,
        data: Vec<u8>,
    },
    Thinking(String),
}

/// 消息角色
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Role {
    User,
    Assistant,
    System,
}

/// 消息元数据（usage / subagent_session_id / large_result_ref 等）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MessageMetadata {
    pub usage: Option<crate::usage::Usage>,
    pub subagent_session_id: Option<String>,
    pub large_result_ref: Option<String>,
    pub model: Option<String>,
    pub thinking_level: Option<crate::model::ThinkingLevel>,
}