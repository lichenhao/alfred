//! Tool 相关纯数据类型
//!
//! 注意：ToolUpdate::Add 含 `Arc<dyn Tool>` 字段——这是 trait 对象，
//! 不属于 proto 层。proto 只定义不含 trait 对象的纯数据部分。
//! ToolUpdate 的完整定义在 alfred-core 中。

use serde::{Deserialize, Serialize};

/// 工具定义（JSON Schema 描述）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

/// 工具调用输入
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolInput {
    pub tool_use_id: String,
    pub input: serde_json::Value,
}

/// 工具调用结果
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolResult {
    pub tool_use_id: String,
    pub content: Vec<crate::message::ContentBlock>,
    pub is_error: bool,
    pub tool_updates: Vec<ToolUpdate>,
    pub metadata: Option<ToolMetadata>,
}

/// 工具调用（从 stream 解析的完整调用）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

/// 工具动态注册/注销
/// 注意：完整版含 `Add { tool: Arc<dyn Tool> }` 变体，在 alfred-core 中定义。
/// proto 版仅含 Remove 和 Add 的纯数据部分（不含 trait 对象）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ToolUpdate {
    /// 动态注册工具（proto 版不含 trait 对象，core 版扩展）
    Add {
        name: String,
        def: ToolDefinition,
    },
    Remove(String),
}

/// 工具元数据
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolMetadata {
    pub usage: Option<crate::usage::Usage>,
    pub subagent_session_id: Option<String>,
    pub large_result_ref: Option<String>,
}

/// 感知类别（工具分类）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum PerceptionCategory {
    Eye,
    Tactile,
    Olfactory,
    Ear,
    Extension,
    Other,
}

/// 缓存作用域
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum CacheScope {
    Global,
    Session,
    None,
}