//! 执行工具 — Bash / Agent / Task / Skill
//!
//! Bash 通过 `Capabilities.shell` 执行命令，Agent/Task/Skill 是编排工具（生成子任务）。

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use alfred_core::sandbox::{AccessMode, CommandSpec};
use alfred_core::shell::ShellOpts;
use alfred_core::tool::Tool;
use alfred_proto::{
    CacheScope, ContentBlock, PerceptionCategory, PermissionDecision, ToolDefinition,
    ToolError, ToolInput, ToolResult,
};

/// Bash 命令执行工具
pub struct BashTool {
    def: ToolDefinition,
}

impl BashTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Bash".to_string(),
                description: "Executes a shell command.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "command": {"type": "string", "description": "The command to execute"},
                        "timeout_ms": {"type": "integer"},
                        "cwd": {"type": "string"}
                    },
                    "required": ["command"]
                }),
            },
        }
    }
}

impl Default for BashTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for BashTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let command = input.input.get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing command".to_string()))?
            .to_string();

        // 解析命令为 CommandSpec（简化：用 sh -c）
        let spec = CommandSpec {
            program: "sh".to_string(),
            args: vec!["-c".to_string(), command.clone()],
        };

        // sandbox 验证命令
        caps.sandbox.validate_command(&spec).await
            .map_err(|e| ToolError::PermissionDenied(format!("{:?}", e)))?;

        // 构建执行选项
        let mut opts = ShellOpts::default();
        if let Some(timeout) = input.input.get("timeout_ms").and_then(|v| v.as_u64()) {
            opts.timeout_ms = Some(timeout);
        }
        if let Some(cwd) = input.input.get("cwd").and_then(|v| v.as_str()) {
            opts.cwd = Some(std::path::PathBuf::from(cwd));
        }

        // 执行
        let output = caps.shell.execute(&spec, &opts).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        let text = format!(
            "exit_code: {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            output.exit_code, output.stdout, output.stderr
        );

        let is_error = output.exit_code != 0;

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(text)],
            is_error,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Ask
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Tactile }
    fn cache_scope(&self) -> CacheScope { CacheScope::None }
}

/// Agent 委派工具（生成子 agent 执行独立任务）
pub struct AgentTool {
    def: ToolDefinition,
}

impl AgentTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Agent".to_string(),
                description: "Runs a high-level agent delegation for a bounded sub-task.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "description": {"type": "string"},
                        "prompt": {"type": "string"},
                        "model": {"type": "string", "enum": ["sonnet", "opus", "haiku"]},
                        "subagent_type": {"type": "string"}
                    },
                    "required": ["description", "prompt"]
                }),
            },
        }
    }
}

impl Default for AgentTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for AgentTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, _caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        // Agent 委派需要上层编排器处理——工具仅返回任务描述
        let description = input.input.get("description")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing description".to_string()))?;

        let model = input.input.get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("sonnet");

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!(
                "agent delegation queued: {} (model: {})", description, model
            ))],
            is_error: false,
            tool_updates: vec![],
            metadata: Some(alfred_proto::ToolMetadata {
                usage: None,
                subagent_session_id: Some(uuid::Uuid::new_v4().to_string()),
                large_result_ref: None,
            }),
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
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// Task 管理工具（创建/更新/列出任务）
pub struct TaskTool {
    def: ToolDefinition,
}

impl TaskTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Task".to_string(),
                description: "Manages session tasks (create/update/list).".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "action": {"type": "string", "enum": ["create", "update", "list", "get"]},
                        "subject": {"type": "string"},
                        "description": {"type": "string"},
                        "task_id": {"type": "string"},
                        "status": {"type": "string", "enum": ["pending", "in_progress", "completed", "deleted"]}
                    },
                    "required": ["action"]
                }),
            },
        }
    }
}

impl Default for TaskTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for TaskTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, _caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let action = input.input.get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing action".to_string()))?;

        let text = match action {
            "create" => {
                let subject = input.input.get("subject")
                    .and_then(|v| v.as_str())
                    .unwrap_or("untitled");
                format!("task created: {} (id: {})", subject, uuid::Uuid::new_v4())
            }
            "list" => "tasks listed (placeholder)".to_string(),
            "update" => {
                let task_id = input.input.get("task_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                format!("task {} updated", task_id)
            }
            "get" => {
                let task_id = input.input.get("task_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                format!("task {} details", task_id)
            }
            _ => return Err(ToolError::InvalidInput(format!("unknown action: {}", action))),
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

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// Skill 调用工具
pub struct SkillTool {
    def: ToolDefinition,
}

impl SkillTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Skill".to_string(),
                description: "Executes a skill within the main conversation.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "skill": {"type": "string"},
                        "args": {"type": "string"}
                    },
                    "required": ["skill"]
                }),
            },
        }
    }
}

impl Default for SkillTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for SkillTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, _caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let skill = input.input.get("skill")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing skill".to_string()))?;
        let args = input.input.get("args")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!("skill '{}' invoked with args: {}", skill, args))],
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
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}