//! BashTool 平台兼容性验证测试
//!
//! 验证 BashTool 在 Windows 和 Unix 上都能执行命令。

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;

use integration_harness::*;
use scripted_provider::*;

use alfred_proto::AgentEvent;

// ═══════════════════════════════════════════════════════════════
// 场景 1：BashTool 在当前平台执行简单命令
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn bash_tool_executes_command_on_current_platform() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    // 根据平台选择命令
    let command = if cfg!(windows) {
        "echo hello"
    } else {
        "echo hello"
    };

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Bash", serde_json::json!({
            "command": command
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Run a shell command.").await;

    // 验证工具被执行（有 ToolResult 事件）
    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e {
            AgentEvent::ToolResult(r) => Some(r),
            _ => None,
        })
        .collect();

    assert!(!tool_results.is_empty(), "should have tool result");

    // 验证结果不包含错误
    let result = &tool_results[0];
    assert!(
        !result.is_error,
        "Bash command should not error on {}, result: {:?}",
        std::env::consts::OS,
        result.content
    );

    // 验证输出包含 "hello"
    let output_text: String = result.content.iter()
        .filter_map(|b| match b {
            alfred_proto::ContentBlock::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");

    assert!(
        output_text.contains("hello"),
        "Bash output should contain 'hello' on {}, got: {}",
        std::env::consts::OS,
        output_text
    );

    println!(
        "[bash_platform] OS={} output={}",
        std::env::consts::OS,
        output_text.lines().nth(1).unwrap_or("")
    );
}

// ═══════════════════════════════════════════════════════════════
// 场景 2：BashTool 通过日志验证执行链路
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn bash_tool_execution_logged_in_event_sink() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Bash", serde_json::json!({
            "command": if cfg!(windows) { "dir" } else { "ls" }
        })),
        ScriptedTurn::text("Done."),
    ]));

    let _events = run_agent_loop(&env, provider, "List directory.").await;

    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();

    // 验证事件链：ToolCall → ToolDispatched → ToolResult
    let types: Vec<&str> = trace.iter().map(|t| t.event_type.as_str()).collect();
    assert!(types.contains(&"ToolCall"), "ToolCall missing");
    assert!(types.contains(&"ToolDispatched"), "ToolDispatched missing");
    assert!(types.contains(&"ToolResult"), "ToolResult missing");

    println!("[bash_logged] trace_types={:?}", types);
}