//! IO 工具 — Read / Write / Edit / Glob / Grep
//!
//! 所有 IO 工具通过 `Capabilities.fs` 访问文件系统，通过 `Capabilities.sandbox` 验证路径。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use alfred_core::tool::Tool;
use alfred_core::sandbox::AccessMode;
use alfred_proto::{
    CacheScope, ContentBlock, PerceptionCategory, PermissionDecision, PermissionRequest,
    PermissionScope, ToolDefinition, ToolError, ToolInput, ToolResult,
};

/// 读取文件内容（受 sandbox 路径验证）
pub struct ReadTool {
    def: ToolDefinition,
}

impl ReadTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Read".to_string(),
                description: "Reads a file from the local filesystem.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "file_path": {"type": "string", "description": "The absolute path to the file to read"},
                        "offset": {"type": "integer", "description": "Line number to start reading from (1-indexed)"},
                        "limit": {"type": "integer", "description": "Maximum number of lines to read"}
                    },
                    "required": ["file_path"]
                }),
            },
        }
    }
}

impl Default for ReadTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ReadTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let path_str = input.input.get("file_path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing file_path".to_string()))?
            .to_string();
        let path = Path::new(&path_str);

        // sandbox 路径验证
        caps.sandbox.validate_path(path, AccessMode::Read).await
            .map_err(|e| ToolError::PermissionDenied(format!("{:?}", e)))?;

        // 通过 fs trait 读取
        let data = caps.fs.read(path).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        let content = String::from_utf8_lossy(&data).to_string();

        // 处理 offset/limit
        let offset = input.input.get("offset").and_then(|v| v.as_u64()).map(|n| n as usize);
        let limit = input.input.get("limit").and_then(|v| v.as_u64()).map(|n| n as usize);

        let final_content = if offset.is_some() || limit.is_some() {
            let lines: Vec<&str> = content.lines().collect();
            let start = offset.map(|o| o.saturating_sub(1)).unwrap_or(0);
            let end = limit.map(|l| (start + l).min(lines.len())).unwrap_or(lines.len());
            lines[start..end.min(lines.len())].join("\n")
        } else {
            content
        };

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(final_content)],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        let path = input.input.get("file_path").and_then(|v| v.as_str()).unwrap_or("");
        PermissionDecision::Allow // read 默认允许（sandbox 会做二次验证）
    }

    fn is_read_only(&self) -> bool { true }
    fn is_concurrency_safe(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Eye }
    fn cache_scope(&self) -> CacheScope { CacheScope::Session }
}

/// 写入文件（受 sandbox + permission 验证）
pub struct WriteTool {
    def: ToolDefinition,
}

impl WriteTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Write".to_string(),
                description: "Writes a file to the local filesystem.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "file_path": {"type": "string"},
                        "content": {"type": "string"}
                    },
                    "required": ["file_path", "content"]
                }),
            },
        }
    }
}

impl Default for WriteTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for WriteTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let path_str = input.input.get("file_path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing file_path".to_string()))?
            .to_string();
        let content = input.input.get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing content".to_string()))?
            .to_string();

        let path = Path::new(&path_str);

        caps.sandbox.validate_path(path, AccessMode::Write).await
            .map_err(|e| ToolError::PermissionDenied(format!("{:?}", e)))?;

        caps.fs.write(path, content.as_bytes()).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!("wrote {} bytes to {}", content.len(), path_str))],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        let path = input.input.get("file_path").and_then(|v| v.as_str()).unwrap_or("");
        // 写操作需要 ask
        PermissionDecision::Ask
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Tactile }
}

/// 编辑文件（字符串替换）
pub struct EditTool {
    def: ToolDefinition,
}

impl EditTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Edit".to_string(),
                description: "Performs exact string replacements in files.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "file_path": {"type": "string"},
                        "old_string": {"type": "string"},
                        "new_string": {"type": "string"},
                        "replace_all": {"type": "boolean"}
                    },
                    "required": ["file_path", "old_string", "new_string"]
                }),
            },
        }
    }
}

impl Default for EditTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for EditTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let path_str = input.input.get("file_path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing file_path".to_string()))?
            .to_string();
        let old_str = input.input.get("old_string")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing old_string".to_string()))?
            .to_string();
        let new_str = input.input.get("new_string")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing new_string".to_string()))?
            .to_string();
        let replace_all = input.input.get("replace_all")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let path = Path::new(&path_str);

        caps.sandbox.validate_path(path, AccessMode::Write).await
            .map_err(|e| ToolError::PermissionDenied(format!("{:?}", e)))?;

        // 读取原文件
        let data = caps.fs.read(path).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;
        let content = String::from_utf8_lossy(&data).to_string();

        // 执行替换
        let new_content = if replace_all {
            content.replace(&old_str, &new_str)
        } else {
            // 检查唯一性
            let count = content.matches(&old_str).count();
            if count == 0 {
                return Err(ToolError::ExecutionFailed("old_string not found".to_string()));
            }
            if count > 1 {
                return Err(ToolError::ExecutionFailed(format!(
                    "old_string appears {} times; use replace_all=true or make it unique", count
                )));
            }
            content.replacen(&old_str, &new_str, 1)
        };

        // 写回
        caps.fs.write(path, new_content.as_bytes()).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!("edited {}", path_str))],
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
        PermissionDecision::Ask
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Tactile }
}

/// Glob 文件匹配
pub struct GlobTool {
    def: ToolDefinition,
}

impl GlobTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Glob".to_string(),
                description: "Fast file pattern matching tool.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "pattern": {"type": "string", "description": "Glob pattern (e.g. **/*.rs)"},
                        "path": {"type": "string", "description": "Directory to search in"}
                    },
                    "required": ["pattern"]
                }),
            },
        }
    }
}

impl Default for GlobTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for GlobTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let pattern = input.input.get("pattern")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing pattern".to_string()))?
            .to_string();
        let base_path = input.input.get("path")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| ".".to_string());

        let dir = Path::new(&base_path);

        caps.sandbox.validate_path(dir, AccessMode::Read).await
            .map_err(|e| ToolError::PermissionDenied(format!("{:?}", e)))?;

        let files = caps.fs.list(dir, &pattern).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        let text = files.iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("\n");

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
    fn is_concurrency_safe(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Eye }
}

/// Grep 内容搜索（基于 regex）
pub struct GrepTool {
    def: ToolDefinition,
}

impl GrepTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Grep".to_string(),
                description: "Searches file contents using regular expressions.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "pattern": {"type": "string"},
                        "path": {"type": "string"},
                        "glob": {"type": "string"},
                        "output_mode": {"type": "string", "enum": ["content", "files_with_matches", "count"]}
                    },
                    "required": ["pattern"]
                }),
            },
        }
    }
}

impl Default for GrepTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for GrepTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let pattern = input.input.get("pattern")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing pattern".to_string()))?
            .to_string();
        let base_path = input.input.get("path")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| ".".to_string());
        let glob = input.input.get("glob")
            .and_then(|v| v.as_str())
            .unwrap_or("**/*");

        let dir = Path::new(&base_path);

        caps.sandbox.validate_path(dir, AccessMode::Read).await
            .map_err(|e| ToolError::PermissionDenied(format!("{:?}", e)))?;

        let regex = regex::Regex::new(&pattern)
            .map_err(|e| ToolError::InvalidInput(format!("invalid regex: {}", e)))?;

        let files = caps.fs.list(dir, glob).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        let mut matches: Vec<String> = Vec::new();
        for file in &files {
            if let Ok(data) = caps.fs.read(file).await {
                let content = String::from_utf8_lossy(&data);
                for (lineno, line) in content.lines().enumerate() {
                    if regex.is_match(line) {
                        matches.push(format!("{}:{}: {}", file.display(), lineno + 1, line));
                    }
                }
            }
        }

        let text = if matches.is_empty() {
            "no matches found".to_string()
        } else {
            matches.join("\n")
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
    fn is_concurrency_safe(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Eye }
}