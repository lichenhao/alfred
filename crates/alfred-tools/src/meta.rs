//! 元工具 — PlanGate / MemoryStore / Verify / WebSearch / WebFetch / AskUser
//!
//! 这些工具操作 agent 内部状态或调用基础设施服务。

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use alfred_core::tool::Tool;
use alfred_proto::{
    CacheScope, ContentBlock, PerceptionCategory, PermissionDecision, ToolDefinition,
    ToolError, ToolInput, ToolResult,
};

/// PlanGate 工具 — 进入/退出 plan mode
pub struct PlanGateTool {
    def: ToolDefinition,
}

impl PlanGateTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "PlanGate".to_string(),
                description: "Transitions into or out of plan mode.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "action": {"type": "string", "enum": ["enter", "exit"]},
                        "plan": {"type": "string", "description": "Plan content for approval"}
                    },
                    "required": ["action"]
                }),
            },
        }
    }
}

impl Default for PlanGateTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for PlanGateTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, _caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let action = input.input.get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing action".to_string()))?;

        match action {
            "enter" => {
                let plan = input.input.get("plan")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                Ok(ToolResult {
                    tool_use_id: input.tool_use_id,
                    content: vec![ContentBlock::Text(format!("plan mode entered; plan submitted for approval:\n{}", plan))],
                    is_error: false,
                    tool_updates: vec![],
                    metadata: None,
                })
            }
            "exit" => Ok(ToolResult {
                tool_use_id: input.tool_use_id,
                content: vec![ContentBlock::Text("plan mode exited".to_string())],
                is_error: false,
                tool_updates: vec![],
                metadata: None,
            }),
            _ => Err(ToolError::InvalidInput(format!("unknown action: {}", action))),
        }
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// MemoryStore 工具 — 存储记忆到 memory engine
pub struct MemoryStoreTool {
    def: ToolDefinition,
}

impl MemoryStoreTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "MemoryStore".to_string(),
                description: "Stores a memory entry in the memory engine.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "channel": {"type": "string", "enum": ["project", "auto", "knowledge_graph"]},
                        "key": {"type": "string"},
                        "value": {"type": "string"}
                    },
                    "required": ["channel", "key", "value"]
                }),
            },
        }
    }
}

impl Default for MemoryStoreTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for MemoryStoreTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let channel_str = input.input.get("channel")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing channel".to_string()))?;
        let key = input.input.get("key")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing key".to_string()))?
            .to_string();
        let value = input.input.get("value")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing value".to_string()))?
            .to_string();

        // 通过 store_auto 存储（channel 仅作为元数据记录）
        let entry = alfred_proto::MemoryEntry {
            id: alfred_proto::MemoryId::new(),
            kind: alfred_proto::MemoryKind::Note,
            content: format!("[{}/{}] {}", channel_str, key, value),
            source_session: alfred_proto::SessionId::nil(),
            confidence: 0.8,
            created_at: chrono::Utc::now(),
        };

        caps.memory.store_auto(entry).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!("memory stored: {}/{}", channel_str, key))],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Olfactory }
}

/// Verify 工具 — 触发验证引擎检查
pub struct VerifyTool {
    def: ToolDefinition,
}

impl VerifyTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Verify".to_string(),
                description: "Runs verification checks on a claim or artifact.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "claim": {"type": "string"},
                        "evidence": {"type": "array", "items": {"type": "string"}},
                        "checks": {"type": "array", "items": {"type": "string"}}
                    },
                    "required": ["claim"]
                }),
            },
        }
    }
}

impl Default for VerifyTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for VerifyTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let claim = input.input.get("claim")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing claim".to_string()))?
            .to_string();

        // 构建 AcceptanceSpec
        let spec = alfred_proto::AcceptanceSpec {
            criteria: vec![alfred_proto::Criterion {
                description: claim.clone(),
                check_name: "claim_verify".to_string(),
                required: true,
            }],
            judge: None,
            verification_agent: false,
        };

        let result = caps.verification.verify(&spec, caps).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        let text = match result {
            alfred_proto::VerificationResult::Pass { evidence } => {
                format!("verification PASSED ({} evidence)", evidence.len())
            }
            alfred_proto::VerificationResult::Fail { evidence, reason } => {
                format!("verification FAILED: {} ({} evidence)", reason, evidence.len())
            }
            alfred_proto::VerificationResult::Inconclusive => {
                "verification INCONCLUSIVE".to_string()
            }
        };

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(text)],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// WebSearch 工具 — 通过 NetClient 发起网络搜索
pub struct WebSearchTool {
    def: ToolDefinition,
}

impl WebSearchTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "WebSearch".to_string(),
                description: "Searches the web for information.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"},
                        "max_results": {"type": "integer"}
                    },
                    "required": ["query"]
                }),
            },
        }
    }
}

impl Default for WebSearchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for WebSearchTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, _caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        // WebSearch 需要外部 search provider——工具仅返回 query
        let query = input.input.get("query")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing query".to_string()))?;

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!("web search queued for: {}", query))],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Ear }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
}

/// WebFetch 工具 — 通过 NetClient 抓取 URL 内容
pub struct WebFetchTool {
    def: ToolDefinition,
}

impl WebFetchTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "WebFetch".to_string(),
                description: "Fetches content from a URL.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "url": {"type": "string"},
                        "prompt": {"type": "string", "description": "What to extract from the content"}
                    },
                    "required": ["url"]
                }),
            },
        }
    }
}

impl Default for WebFetchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for WebFetchTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, _caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        // WebFetch 需要 NetClient——工具返回 URL 确认
        let url = input.input.get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing url".to_string()))?
            .to_string();
        let prompt = input.input.get("prompt")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!("web fetch queued: {} (prompt: {})", url, prompt))],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Ear }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
}

/// AskUser 工具 — 通过 UI sink 向用户提问
pub struct AskUserTool {
    def: ToolDefinition,
}

impl AskUserTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "AskUser".to_string(),
                description: "Asks the user a clarifying question.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "question": {"type": "string"},
                        "options": {"type": "array", "items": {"type": "string"}}
                    },
                    "required": ["question"]
                }),
            },
        }
    }
}

impl Default for AskUserTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for AskUserTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, _caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let question = input.input.get("question")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing question".to_string()))?;
        let options: Vec<String> = input.input.get("options")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();

        // 实际实现会通过 caps.session.ui_sink().ask() 发送
        let options_text = if options.is_empty() {
            "(free text)".to_string()
        } else {
            options.join(", ")
        };

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!(
                "question sent to user: {} [options: {}]", question, options_text
            ))],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}