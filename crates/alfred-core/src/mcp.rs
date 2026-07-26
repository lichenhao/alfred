//! McpRegistry trait + MCP 配置类型

use async_trait::async_trait;

use alfred_proto::{ToolDefinition, ToolError, ToolResult};

use crate::capability::Capabilities;

/// MCP 注册表 trait
#[async_trait]
pub trait McpRegistry: Send + Sync {
    async fn list_servers(&self) -> Vec<McpServerInfo>;
    async fn list_tools(&self, server: &str) -> Result<Vec<ToolDefinition>, McpError>;
    async fn call_tool(
        &self,
        server: &str,
        name: &str,
        input: serde_json::Value,
        caps: &Capabilities,
    ) -> Result<ToolResult, McpError>;
    async fn list_resources(&self, server: &str) -> Result<Vec<McpResource>, McpError>;
    async fn read_resource(&self, server: &str, uri: &str) -> Result<Vec<u8>, McpError>;
    fn register_server(&self, config: McpServerConfig);
    async fn reconnect(&self, server: &str) -> Result<(), McpError>;
}

/// MCP 服务器信息
#[derive(Debug, Clone)]
pub struct McpServerInfo {
    pub name: String,
    pub version: String,
    pub connected: bool,
}

/// MCP 服务器配置
#[derive(Debug, Clone)]
pub struct McpServerConfig {
    pub name: String,
    pub transport: McpTransport,
    pub auth: Option<McpAuth>,
}

/// MCP 传输方式
#[derive(Debug, Clone)]
pub enum McpTransport {
    Stdio { command: String, args: Vec<String> },
    Http { url: String },
    WebSocket { url: String },
}

/// MCP 认证
#[derive(Debug, Clone)]
pub enum McpAuth {
    ApiKey(String),
    OAuth { token: String, refresh_token: Option<String> },
}

/// MCP 资源
#[derive(Debug, Clone)]
pub struct McpResource {
    pub uri: String,
    pub name: String,
    pub mime_type: Option<String>,
}

/// MCP 错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum McpError {
    #[error("server not found: {0}")]
    ServerNotFound(String),
    #[error("connection failed: {0}")]
    ConnectionFailed(String),
    #[error("tool not found: {0}")]
    ToolNotFound(String),
    #[error("execution error: {0}")]
    ExecutionError(String),
}

/// Noop 实现
pub struct NoopMcpRegistry;

#[async_trait]
impl McpRegistry for NoopMcpRegistry {
    async fn list_servers(&self) -> Vec<McpServerInfo> {
        vec![]
    }

    async fn list_tools(&self, _: &str) -> Result<Vec<ToolDefinition>, McpError> {
        Ok(vec![])
    }

    async fn call_tool(
        &self,
        _: &str,
        _: &str,
        _: serde_json::Value,
        _: &Capabilities,
    ) -> Result<ToolResult, McpError> {
        Err(McpError::ServerNotFound("noop".to_string()))
    }

    async fn list_resources(&self, _: &str) -> Result<Vec<McpResource>, McpError> {
        Ok(vec![])
    }

    async fn read_resource(&self, _: &str, _: &str) -> Result<Vec<u8>, McpError> {
        Ok(vec![])
    }

    fn register_server(&self, _: McpServerConfig) {}

    async fn reconnect(&self, _: &str) -> Result<(), McpError> {
        Ok(())
    }
}