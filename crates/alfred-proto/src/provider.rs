//! Provider 相关纯数据类型
//!
//! 注意：ProviderCtx 含 `Arc<dyn UsageSink>` + `CancellationToken` + `Span`，
//! 属于 alfred-core。ProviderStream 是 `Pin<Box<dyn Stream>>`，也属于 core。
//! proto 只定义 ProviderRequest 及其纯数据字段类型。

use serde::{Deserialize, Serialize};

use crate::model::ThinkingParams;
use crate::stream::CacheBreakpoint;
use crate::tool::ToolDefinition;

/// Provider 请求（per-call）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderRequest {
    pub model: String,
    pub messages: Vec<ProviderMessage>,
    pub tools: Vec<ToolDefinition>,
    pub system_prompt: String,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub tool_choice: ToolChoice,
    pub cache_control: Vec<CacheBreakpoint>,
    pub credential: Credential,
    pub thinking: ThinkingParams,
}

/// Provider 消息格式（由 Conversation::render_for_provider 生成）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderMessage {
    pub role: String,
    pub content: Vec<ProviderContent>,
}

/// Provider 内容块（provider-specific 序列化格式）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ProviderContent {
    Text(String),
    ToolUse { id: String, name: String, input: serde_json::Value },
    ToolResult { tool_use_id: String, content: String, is_error: bool },
    Image { media_type: String, data: String },
    CacheBreakpoint,
}

/// 工具选择策略
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ToolChoice {
    Auto,
    Any,
    None,
    Specific { name: String },
}

impl Default for ToolChoice {
    fn default() -> Self {
        Self::Auto
    }
}

/// 凭证（per-call，多租户隔离）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Credential {
    ApiKey(String),
    OAuth { token: String, refresh_token: Option<String> },
    None,
}

/// Provider 能力声明
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderCaps {
    pub supports_thinking: bool,
    pub supports_vision: bool,
    pub supports_cache_control: bool,
    pub supports_tool_choice: bool,
    pub max_context_tokens: u32,
    pub max_output_tokens: u32,
}