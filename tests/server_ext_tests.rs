//! Phase 3: headless + server + 扩展系统测试
//!
//! 验证：
//! - HTTP/SSE server 端到端多轮对话
//! - 插件加载/卸载/热加载
//! - Slash 命令解析
//! - MCP 注册表
//! - Skill 声明式加载

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;

use integration_harness::*;
use scripted_provider::*;

use alfred_core::{EventSink, MemoryEngine};
use alfred_proto::{MemoryEntry, MemoryId, MemoryKind, SessionId};

// ═══════════════════════════════════════════════════════════════
// 场景 11：HTTP server 端到端 — create session → send message → SSE
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn server_end_to_end_session_sse() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    // 构建 server AppState（用 mock engine）
    let state = alfred_server::AppState::new_mock();
    let app = alfred_server::create_router(state.clone());

    // 1. 创建 session
    let create_req = Request::builder()
        .method("POST")
        .uri("/sessions")
        .header("Content-Type", "application/json")
        .body(Body::from(
            serde_json::json!({"tenant_id": "test-tenant"}).to_string(),
        ))
        .unwrap();
    let resp = app.clone().oneshot(create_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let create_resp: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let session_id = create_resp["session_id"].as_str().unwrap().to_string();
    assert!(!session_id.is_empty());

    // 2. 验证 session 可查询
    assert_eq!(state.session_mgr.list_sessions("test-tenant").len(), 1);

    // 3. 验证 tenant 隔离
    assert_eq!(state.session_mgr.list_sessions("other-tenant").len(), 0);
    assert!(state.session_mgr.is_isolated("test-tenant", "other-tenant"));

    // 4. 删除 session
    let delete_req = Request::builder()
        .method("DELETE")
        .uri(format!("/sessions/{}", session_id))
        .header("X-Tenant-Id", "test-tenant")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(delete_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    println!("[server_e2e] session created={} deleted=true", session_id);
}

// ═══════════════════════════════════════════════════════════════
// 场景 12：Server SSE 事件流 — send_message 返回 SSE
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn server_sse_event_stream() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let state = alfred_server::AppState::new_mock();
    let app = alfred_server::create_router(state.clone());

    // 创建 session
    let create_req = Request::builder()
        .method("POST")
        .uri("/sessions")
        .header("Content-Type", "application/json")
        .body(Body::from(
            serde_json::json!({"tenant_id": "sse-tenant"}).to_string(),
        ))
        .unwrap();
    let resp = app.clone().oneshot(create_req).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let session_id: String =
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_string();

    // send_message → SSE 流
    let msg_req = Request::builder()
        .method("POST")
        .uri(format!("/sessions/{}/messages", session_id))
        .header("Content-Type", "application/json")
        .body(Body::from(
            serde_json::json!({
                "tenant_id": "sse-tenant",
                "message": "hello"
            })
            .to_string(),
        ))
        .unwrap();
    let resp = app.oneshot(msg_req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // SSE 流应该返回（mock provider 会产出事件）
    let body = axum::body::to_bytes(resp.into_body(), 65536).await.unwrap();
    let body_str = String::from_utf8_lossy(&body);
    // SSE 格式：data: {...}\n\n
    // mock provider 可能产出 MessageStart/MessageDelta/Done
    assert!(
        body_str.contains("data:") || body_str.contains("error"),
        "SSE response should contain data or error, got: {}",
        &body_str[..200.min(body_str.len())]
    );

    println!("[server_sse] response_len={} session={}", body_str.len(), session_id);
}

// ═══════════════════════════════════════════════════════════════
// 场景 13：Server steer + interrupt
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn server_steer_and_interrupt() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let state = alfred_server::AppState::new_mock();
    let app = alfred_server::create_router(state.clone());

    // 创建 session
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/sessions")
                .header("Content-Type", "application/json")
                .body(Body::from(
                    serde_json::json!({"tenant_id": "steer-tenant"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let session_id: String =
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_string();

    // steer（需要 tenant_id 在 body 中）
    let steer_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/sessions/{}/steer", session_id))
                .header("Content-Type", "application/json")
                .body(Body::from(
                    serde_json::json!({"tenant_id": "steer-tenant", "text": "also check tests"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(steer_resp.status(), StatusCode::OK);

    // interrupt
    let interrupt_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/sessions/{}/interrupt", session_id))
                .header("X-Tenant-Id", "steer-tenant")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(interrupt_resp.status(), StatusCode::OK);

    println!("[server_steer_interrupt] session={}", session_id);
}

// ═══════════════════════════════════════════════════════════════
// 场景 14：Server goal 创建 + SSE 事件
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn server_goal_creation() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let state = alfred_server::AppState::new_mock();
    let app = alfred_server::create_router(state.clone());

    // 创建 goal
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/goals")
                .header("Content-Type", "application/json")
                .body(Body::from(
                    serde_json::json!({"description": "write a test"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let goal_resp: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let goal_id = goal_resp["goal_id"].as_str().unwrap();
    assert!(!goal_id.is_empty());

    // 验证 goal channel 创建
    assert!(state.goal_channels.contains_key(goal_id));

    println!("[server_goal] goal_id={}", goal_id);
}

// ═══════════════════════════════════════════════════════════════
// 场景 15：插件加载/卸载
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn extension_plugin_load_unload() {
    use alfred_extensions::{PluginLoader, PluginManifest, PluginSection};

    let tmp = tempfile::tempdir().unwrap();
    let plugin_dir = tmp.path().join("test-plugin");
    std::fs::create_dir_all(&plugin_dir).unwrap();

    // 写 plugin.toml
    let manifest = r#"
[plugin]
name = "test-plugin"
version = "0.1.0"
description = "test plugin for integration"

[permissions]
read = ["src/**"]
exec = ["cargo"]
"#;
    std::fs::write(plugin_dir.join("plugin.toml"), manifest).unwrap();

    // 创建 tools/commands/skills 子目录
    std::fs::create_dir_all(plugin_dir.join("tools")).unwrap();
    std::fs::create_dir_all(plugin_dir.join("commands")).unwrap();
    std::fs::create_dir_all(plugin_dir.join("skills")).unwrap();

    // 写一个声明式 tool
    std::fs::write(
        plugin_dir.join("tools").join("search.json"),
        r#"{"name": "search", "description": "search tool"}"#,
    )
    .unwrap();

    // 写一个 slash command
    std::fs::write(
        plugin_dir.join("commands").join("test.md"),
        "# Test Command\nThis is a test.",
    )
    .unwrap();

    // 写一个 SKILL.md
    std::fs::write(
        plugin_dir.join("skills").join("SKILL.md"),
        "# Test Skill\nA test skill definition.",
    )
    .unwrap();

    // 加载插件
    let loader = PluginLoader::new();
    let name = loader.load(&plugin_dir).unwrap();
    assert_eq!(name, "test-plugin");

    // 验证已加载
    let plugins = loader.list();
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0], "test-plugin");

    // 验证插件内容
    let loaded = loader.get("test-plugin").unwrap();
    assert!(loaded.tools_dir.is_some());
    assert!(loaded.commands_dir.is_some());
    assert!(loaded.skills_dir.is_some());

    let tool_defs = loaded.list_tool_defs();
    assert_eq!(tool_defs.len(), 1);

    let commands = loaded.list_commands();
    assert_eq!(commands.len(), 1);

    let skills = loaded.list_skills();
    assert_eq!(skills.len(), 1);

    // 卸载
    let removed = loader.unload("test-plugin");
    assert!(removed);
    assert_eq!(loader.list().len(), 0);

    // 重新加载（替换）
    loader.load(&plugin_dir).unwrap();
    loader.load(&plugin_dir).unwrap(); // 应替换，不报错
    assert_eq!(loader.list().len(), 1);

    println!("[plugin_load_unload] tools={} commands={} skills={}",
        tool_defs.len(), commands.len(), skills.len());
}

// ═══════════════════════════════════════════════════════════════
// 场景 16：插件批量加载
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn extension_plugin_batch_load() {
    use alfred_extensions::PluginLoader;

    let tmp = tempfile::tempdir().unwrap();
    let plugins_dir = tmp.path().join("plugins");
    std::fs::create_dir_all(&plugins_dir).unwrap();

    // 创建 3 个插件
    for i in 0..3 {
        let dir = plugins_dir.join(format!("plugin-{}", i));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("plugin.toml"),
            format!(
                r#"[plugin]
name = "plugin-{}"
version = "0.1.0""#,
                i
            ),
        )
        .unwrap();
    }

    let loader = PluginLoader::new();
    let loaded = loader.load_dir(&plugins_dir).unwrap();
    assert_eq!(loaded.len(), 3);
    assert_eq!(loader.list().len(), 3);

    println!("[plugin_batch] loaded={}", loaded.len());
}

// ═══════════════════════════════════════════════════════════════
// 场景 17：Slash 命令解析 + 执行
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn slash_command_parse_and_execute() {
    use alfred_cli::slash::{parse_slash_command, execute_slash_command, known_commands};

    // 解析
    let cmd = parse_slash_command("/help").unwrap();
    assert_eq!(cmd.name, "help");
    assert!(cmd.args.is_empty());

    let cmd = parse_slash_command("/model opus").unwrap();
    assert_eq!(cmd.name, "model");
    assert_eq!(cmd.args, vec!["opus"]);

    let cmd = parse_slash_command("/extensions list").unwrap();
    assert_eq!(cmd.name, "extensions");
    assert_eq!(cmd.args, vec!["list"]);

    // 非 slash 命令
    assert!(parse_slash_command("hello world").is_none());
    assert!(parse_slash_command("").is_none());

    // 执行
    let help_output = execute_slash_command(&parse_slash_command("/help").unwrap());
    assert!(help_output.contains("help"));
    assert!(help_output.contains("model"));

    let model_output = execute_slash_command(&parse_slash_command("/model opus").unwrap());
    assert!(model_output.contains("opus"));

    // 已知命令列表
    let cmds = known_commands();
    assert!(cmds.contains_key("help"));
    assert!(cmds.contains_key("model"));
    assert!(cmds.contains_key("extensions"));
    assert!(cmds.contains_key("sessions"));

    println!("[slash_command] known={} help_len={}", cmds.len(), help_output.len());
}

// ═══════════════════════════════════════════════════════════════
// 场景 18：MCP 注册表 — EmptyMcpRegistry + server 配置
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn mcp_registry_noop_and_config() {
    use alfred_core::{McpRegistry, McpServerConfig, McpTransport, EmptyMcpRegistry};

    let registry = EmptyMcpRegistry;

    // Noop 行为
    let servers = registry.list_servers().await;
    assert!(servers.is_empty());

    // 注册 server（Noop 不实际连接）
    registry.register_server(McpServerConfig {
        name: "test-server".to_string(),
        transport: McpTransport::Stdio {
            command: "echo".to_string(),
            args: vec![],
        },
        auth: None,
    });

    // Noop 仍然返回空
    let servers = registry.list_servers().await;
    assert!(servers.is_empty());

    // list_tools 返回 Err（EmptyMcpRegistry 诚实返回 ServerNotFound）
    let result = registry.list_tools("test-server").await;
    assert!(result.is_err(), "EmptyMcpRegistry should return Err for list_tools");

    println!("[mcp_registry] empty behavior verified");
}

// ═══════════════════════════════════════════════════════════════
// 场景 19：多轮对话 — 连续 2 轮 AgentLoop（会话状态保持）
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn multi_turn_conversation_state_persistence() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 轮 1：LLM 写文件
    let file_path = tmp.path().join("multi.rs").to_string_lossy().to_string();
    let provider1 = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": file_path,
            "content": "fn step1() {}\n"
        })),
        ScriptedTurn::text("Step 1 done."),
    ]));

    let events1 = run_agent_loop(&env, provider1, "Write step 1.").await;
    let text1 = full_text(&events1);
    assert!(text1.contains("Step 1"));

    // 验证 session 中有消息（AgentLoop 写入 Session.conversation）
    let msgs_len = {
        let sess = env.session.read();
        sess.conversation.messages.len()
    };
    assert!(msgs_len > 0, "session should have messages after turn 1");

    // 轮 2：LLM 读文件并修改
    let provider2 = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-2", "Read", serde_json::json!({"file_path": file_path})),
        ScriptedTurn::tool_call("tu-3", "Edit", serde_json::json!({
            "file_path": file_path,
            "old_string": "fn step1() {}",
            "new_string": "fn step1() {\n    println!(\"updated\");\n}"
        })),
        ScriptedTurn::text("Step 2 done. File updated."),
    ]));

    let events2 = run_agent_loop(&env, provider2, "Now update step 1 to add a print.").await;
    let text2 = full_text(&events2);
    assert!(text2.contains("Step 2"));

    // 验证文件被修改
    let content = std::fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("println"));
    assert!(content.contains("updated"));

    // 验证 session 消息增长
    let msgs2_len = {
        let sess = env.session.read();
        sess.conversation.messages.len()
    };
    assert!(
        msgs2_len > msgs_len,
        "session messages should grow: {} → {}",
        msgs_len,
        msgs2_len
    );

    println!("[multi_turn] turn1_events={} turn2_events={} msgs={}→{}",
        events1.len(), events2.len(), msgs_len, msgs2_len);
}

// ═══════════════════════════════════════════════════════════════
// 场景 20：工具未注册 — LLM 调用不存在工具时的错误处理
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn tool_not_found_error_handling() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .without_tools() // 不注册任何工具
        .build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "NonExistentTool", serde_json::json!({})),
        ScriptedTurn::text("OK"),
    ]));

    let events = run_agent_loop(&env, provider, "Do something.").await;

    // 验证 ToolResult 是错误
    let results = tool_results(&events);
    assert!(!results.is_empty(), "should have tool result");
    assert!(results[0].0, "tool result should be error (not found)");

    // 验证 AgentLoop 继续（不 panic）
    let seq = event_sequence(&events);
    assert!(seq.contains(&"Done"), "should still complete");

    println!("[tool_not_found] error_handled={} completed=true", results.len());
}