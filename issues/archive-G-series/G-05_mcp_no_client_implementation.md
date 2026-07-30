# G-05: MCP 仅 trait 定义无客户端实现 — 无法接入外部工具生态

> 优先级：P1（功能缺失）
> 创建日期：2026-07-29
> 关联：G-01（NoopMcpRegistry）

## 问题

MCP (Model Context Protocol) 是 agent 产品连接外部工具生态的核心能力。当前项目仅有 `McpRegistry` trait 定义和 `NoopMcpRegistry` 空壳，**没有任何 MCP 客户端实现**——无法连接任何 MCP server，无法调用外部工具，无法读取外部资源。

## 证据

### 仅 trait 定义

`crates/alfred-core/src/mcp.rs` — `McpRegistry` trait 定义 7 个方法：
```rust
pub trait McpRegistry: Send + Sync {
    async fn list_servers(&self) -> Vec<McpServerInfo>;
    async fn list_tools(&self, server: &str) -> Result<Vec<ToolInfo>, McpError>;
    async fn call_tool(/* ... */) -> Result<ToolResult, McpError>;
    async fn list_resources(&self, server: &str) -> Result<Vec<ResourceInfo>, McpError>;
    async fn read_resource(&self, server: &str, uri: &str) -> Result<Vec<u8>, McpError>;
    fn register_server(&self, config: McpServerConfig);
    async fn reconnect(&self, server: &str) -> Result<(), McpError>;
}
```

### 唯一实现是 Noop

`NoopMcpRegistry` (mcp.rs:80-114) 所有方法返回空值或错误：
- `list_servers → vec![]`
- `call_tool → Err(ServerNotFound("noop"))`
- `register_server(){}` — 静默丢弃配置

### 无 MCP 客户端代码

全项目搜索 MCP 协议实现（JSON-RPC、stdio/SSE transport、server handshake）：
- 无 `McpClient` 结构体
- 无 MCP 协议消息类型（`initialize`/`tools/list`/`tools/call`）
- 无 transport 层（stdio pipe / SSE connection）
- `McpServerConfig` 定义存在但 `register_server` 丢弃它

## 与参考产品对照

- **claude-code**：有完整 MCP 客户端实现，支持 stdio 和 SSE transport，可连接任意 MCP server，动态注册外部工具
- **pi**：有 `splitDeferredTools` 机制，工具可动态扩展（`addedToolNames`），支持运行时加载新工具
- **metacodes**：工具系统支持 `deferred` 标记，动态工具（MCP/Skill）运行时构造 `InputSchema`

## 影响

- **无法接入 MCP 生态**：不能使用任何 MCP server 提供的工具（如数据库查询、API 调用、文件系统扩展）
- **工具系统封闭**：只能使用 15 个内置工具，无法扩展
- **与 claude-code/pi 的工具扩展能力差距巨大**

## 修复方案

1. 新建 `crates/alfred-mcp/` crate，实现 MCP 客户端：
   - `McpClient` — JSON-RPC 客户端，支持 `initialize`/`tools/list`/`tools/call`/`resources/list`/`resources/read`
   - `StdioTransport` — 通过子进程 stdio 通信
   - `SseTransport` — 通过 SSE 连接远程 MCP server
2. `McpRegistryImpl` — 管理多个 `McpClient`，实现 `McpRegistry` trait
   - `register_server` 真正建立连接
   - `call_tool` 转发到对应 server 的 `McpClient`
3. AgentLoop 的 tool dispatch 集成 MCP 工具：将 MCP server 的 tools 动态注册到工具目录
4. 配置文件支持 MCP server 定义（command/args/env/transport）

## 验收

- 能通过配置注册一个 stdio MCP server（如 `npx -y @modelcontextprotocol/server-filesystem`）
- `list_tools` 返回该 server 提供的工具列表
- `call_tool` 能调用外部工具并返回结果
- AgentLoop 能自动发现并使用 MCP 注册的工具
- 黑盒测试：配置 MCP server 后，agent 能调用外部工具完成任务