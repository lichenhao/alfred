//! StdioMcpRegistry — MCP 客户端 stdio 传输实现
//!
//! 借鉴 ARCHITECTURE.md §16：通过子进程 JSON-RPC 与 MCP server 通信。
//! 传输方式：spawn 子进程 → stdin/stdout 行分隔 JSON-RPC → 解析响应。
//!
//! 架构：每个 server 连接持有一个 reader task，持续读取 stdout 行，
//! 按 JSON-RPC id 分发到 oneshot channel。request() 通过 pending map
//! 注册 channel → 写 stdin → await channel 接收。

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, oneshot};
use tokio::task::JoinHandle;

use alfred_proto::{ToolDefinition, ToolResult};

use crate::capability::Capabilities;
use crate::mcp::{
    McpError, McpRegistry, McpResource, McpServerConfig, McpServerInfo, McpTransport,
};

type PendingMap = Arc<tokio::sync::Mutex<HashMap<u64, oneshot::Sender<serde_json::Value>>>>;

/// 每个连接的 server 状态
struct ConnectedServer {
    info: RwLock<McpServerInfo>,
    stdin: Mutex<tokio::process::ChildStdin>,
    #[expect(dead_code)]
    child: Mutex<Option<Child>>,
    next_id: Mutex<u64>,
    pending: PendingMap,
    _reader_handle: Mutex<Option<JoinHandle<()>>>,
}

/// StdioMcpRegistry — 通过 stdio 管理多个 MCP server 子进程
pub struct StdioMcpRegistry {
    servers: RwLock<HashMap<String, Arc<ConnectedServer>>>,
    configs: RwLock<Vec<McpServerConfig>>,
}

impl StdioMcpRegistry {
    pub fn new() -> Self {
        Self {
            servers: RwLock::new(HashMap::new()),
            configs: RwLock::new(Vec::new()),
        }
    }

    /// 从配置列表构造（lazy connect on first use）
    pub fn with_configs(configs: Vec<McpServerConfig>) -> Self {
        Self {
            servers: RwLock::new(HashMap::new()),
            configs: RwLock::new(configs),
        }
    }

    /// 连接到指定 server（如果尚未连接）
    async fn ensure_connected(&self, name: &str) -> Result<Arc<ConnectedServer>, McpError> {
        // 检查是否已连接
        {
            let servers = self.servers.read();
            if let Some(conn) = servers.get(name) {
                if conn.info.read().connected {
                    return Ok(conn.clone());
                }
            }
        }

        // 查找配置
        let config = {
            let configs = self.configs.read();
            configs.iter().find(|c| c.name == name).cloned()
        };

        let config = config.ok_or_else(|| McpError::ServerNotFound(name.to_string()))?;

        match &config.transport {
            McpTransport::Stdio { command, args } => {
                let mut cmd = Command::new(command);
                cmd.args(args);
                cmd.stdin(Stdio::piped());
                cmd.stdout(Stdio::piped());
                cmd.stderr(Stdio::piped());
                cmd.kill_on_drop(true);

                let mut child = cmd.spawn().map_err(|e| {
                    McpError::ConnectionFailed(format!("spawn {command}: {e}"))
                })?;

                let stdin = child.stdin.take().ok_or_else(|| {
                    McpError::ConnectionFailed("no stdin".to_string())
                })?;
                let stdout = child.stdout.take().ok_or_else(|| {
                    McpError::ConnectionFailed("no stdout".to_string())
                })?;

                let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));

                // 启动 reader task：持续读取 stdout 行，按 id 分发
                let reader_pending = pending.clone();
                let reader_handle = tokio::spawn(async move {
                    let mut reader = BufReader::new(stdout);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line).await {
                            Ok(0) => break, // EOF
                            Ok(_) => {
                                if let Ok(resp) = serde_json::from_str::<serde_json::Value>(&line) {
                                    if let Some(id) = resp.get("id").and_then(|v| v.as_u64()) {
                                        let mut map = reader_pending.lock().await;
                                        if let Some(sender) = map.remove(&id) {
                                            let result = resp.get("result")
                                                .cloned()
                                                .unwrap_or(serde_json::Value::Null);
                                            let _ = sender.send(result);
                                        }
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                });

                let server = Arc::new(ConnectedServer {
                    info: RwLock::new(McpServerInfo {
                        name: name.to_string(),
                        version: "unknown".to_string(),
                        connected: false,
                    }),
                    stdin: Mutex::new(stdin),
                    child: Mutex::new(Some(child)),
                    next_id: Mutex::new(1),
                    pending,
                    _reader_handle: Mutex::new(Some(reader_handle)),
                });

                // 发送 initialize 请求
                let init_result = Self::do_request(&server, "initialize", serde_json::json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "alfred", "version": "0.1.0" }
                })).await;

                match init_result {
                    Ok(resp) => {
                        let server_name = resp.get("serverInfo")
                            .and_then(|s| s.get("name"))
                            .and_then(|n| n.as_str())
                            .unwrap_or(name);
                        let version = resp.get("serverInfo")
                            .and_then(|s| s.get("version"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown");

                        server.info.write().connected = true;
                        server.info.write().name = server_name.to_string();
                        server.info.write().version = version.to_string();

                        tracing::info!(server = %server_name, version = %version, "MCP server connected via stdio");
                    }
                    Err(e) => {
                        return Err(McpError::ConnectionFailed(format!("initialize failed: {e}")));
                    }
                }

                let mut servers = self.servers.write();
                servers.insert(name.to_string(), server.clone());
                Ok(server)
            }
            McpTransport::Http { .. } => Err(McpError::ConnectionFailed(
                "HTTP transport not yet implemented".to_string(),
            )),
            McpTransport::WebSocket { .. } => Err(McpError::ConnectionFailed(
                "WebSocket transport not yet implemented".to_string(),
            )),
        }
    }

    /// 发送 JSON-RPC 请求并通过 reader task 接收响应
    async fn do_request(
        server: &Arc<ConnectedServer>,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, McpError> {
        let id = {
            let mut next_id = server.next_id.lock().await;
            let id_val = *next_id;
            *next_id += 1;
            id_val
        };

        let request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        let request_line = serde_json::to_string(&request)
            .map_err(|e| McpError::ExecutionError(format!("serialize: {e}")))?;

        // 注册 pending channel
        let (tx, rx) = oneshot::channel();
        {
            let mut map = server.pending.lock().await;
            map.insert(id, tx);
        }

        // 写入 stdin（每行一个 JSON-RPC 消息）
        {
            let mut stdin = server.stdin.lock().await;
            stdin.write_all(request_line.as_bytes()).await
                .map_err(|e| McpError::ExecutionError(format!("write stdin: {e}")))?;
            stdin.write_all(b"\n").await
                .map_err(|e| McpError::ExecutionError(format!("write newline: {e}")))?;
            stdin.flush().await
                .map_err(|e| McpError::ExecutionError(format!("flush stdin: {e}")))?;
        }

        // 等待 reader task 分发响应
        match tokio::time::timeout(
            std::time::Duration::from_secs(30),
            rx,
        ).await {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(_)) => Err(McpError::ConnectionFailed("response channel closed".to_string())),
            Err(_) => {
                // 超时——清理 pending
                let mut map = server.pending.lock().await;
                map.remove(&id);
                Err(McpError::ExecutionError(format!("request '{}' timeout (30s)", method)))
            }
        }
    }

    /// 向已连接的 server 发送请求
    async fn request(
        &self,
        server: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, McpError> {
        let conn = self.ensure_connected(server).await?;
        Self::do_request(&conn, method, params).await
    }
}

impl Default for StdioMcpRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl McpRegistry for StdioMcpRegistry {
    async fn list_servers(&self) -> Vec<McpServerInfo> {
        let servers = self.servers.read();
        let configs = self.configs.read();

        let mut result: Vec<McpServerInfo> = servers
            .values()
            .map(|c| c.info.read().clone())
            .collect();

        for config in configs.iter() {
            if !servers.contains_key(&config.name) {
                result.push(McpServerInfo {
                    name: config.name.clone(),
                    version: "not connected".to_string(),
                    connected: false,
                });
            }
        }
        result
    }

    async fn list_tools(&self, server: &str) -> Result<Vec<ToolDefinition>, McpError> {
        let result = self.request(server, "tools/list", serde_json::json!({})).await?;
        let tools = result.get("tools").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        Ok(tools.iter().filter_map(|t| {
            let name = t.get("name").and_then(|n| n.as_str())?;
            let description = t.get("description").and_then(|d| d.as_str()).unwrap_or("");
            let input_schema = t.get("inputSchema").cloned().unwrap_or(serde_json::json!({}));
            Some(ToolDefinition {
                name: name.to_string(),
                description: description.to_string(),
                input_schema,
            })
        }).collect())
    }

    async fn call_tool(
        &self,
        server: &str,
        name: &str,
        input: serde_json::Value,
        _caps: &Capabilities,
    ) -> Result<ToolResult, McpError> {
        let params = serde_json::json!({ "name": name, "arguments": input });
        let result = self.request(server, "tools/call", params).await?;
        let content_text = result.get("content")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|item| item.get("text"))
            .and_then(|t| t.as_str())
            .unwrap_or("");
        let is_error = result.get("isError").and_then(|e| e.as_bool()).unwrap_or(false);

        Ok(ToolResult {
            tool_use_id: String::new(),
            content: vec![alfred_proto::ContentBlock::Text(content_text.to_string())],
            is_error,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn list_resources(&self, server: &str) -> Result<Vec<McpResource>, McpError> {
        let result = self.request(server, "resources/list", serde_json::json!({})).await?;
        let resources = result.get("resources").and_then(|r| r.as_array()).cloned().unwrap_or_default();
        Ok(resources.iter().filter_map(|r| {
            Some(McpResource {
                uri: r.get("uri")?.as_str()?.to_string(),
                name: r.get("name")?.as_str()?.to_string(),
                mime_type: r.get("mimeType").and_then(|m| m.as_str()).map(|s| s.to_string()),
            })
        }).collect())
    }

    async fn read_resource(&self, server: &str, uri: &str) -> Result<Vec<u8>, McpError> {
        let result = self.request(server, "resources/read", serde_json::json!({"uri": uri})).await?;
        let text = result.get("contents")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("text"))
            .and_then(|t| t.as_str())
            .unwrap_or("");
        Ok(text.as_bytes().to_vec())
    }

    fn register_server(&self, config: McpServerConfig) {
        tracing::info!(server = %config.name, "MCP server registered");
        self.configs.write().push(config);
    }

    async fn reconnect(&self, server: &str) -> Result<(), McpError> {
        {
            let mut servers = self.servers.write();
            servers.remove(server);
        }
        self.ensure_connected(server).await.map(|_| ())
    }
}
