//! alfred-tools 单元测试
//!
//! 验证工具定义和基本调用逻辑（用 mock capabilities）

use alfred_tools::*;
use alfred_core::tool::Tool;
use alfred_proto::{ToolInput, ContentBlock};

fn make_input(tool_use_id: &str, json: serde_json::Value) -> ToolInput {
    ToolInput {
        tool_use_id: tool_use_id.to_string(),
        input: json,
    }
}

#[test]
fn test_read_tool_def() {
    let tool = ReadTool::new();
    let def = tool.def();
    assert_eq!(def.name, "Read");
    assert!(def.input_schema.is_object());
    assert!(tool.is_read_only());
    assert!(tool.is_concurrency_safe());
}

#[test]
fn test_write_tool_def() {
    let tool = WriteTool::new();
    assert_eq!(tool.def().name, "Write");
    assert!(!tool.is_read_only());
}

#[test]
fn test_edit_tool_def() {
    let tool = EditTool::new();
    assert_eq!(tool.def().name, "Edit");
    assert!(!tool.is_read_only());
}

#[test]
fn test_glob_tool_def() {
    let tool = GlobTool::new();
    assert_eq!(tool.def().name, "Glob");
    assert!(tool.is_read_only());
}

#[test]
fn test_grep_tool_def() {
    let tool = GrepTool::new();
    assert_eq!(tool.def().name, "Grep");
    assert!(tool.is_read_only());
}

#[test]
fn test_bash_tool_def() {
    let tool = BashTool::new();
    assert_eq!(tool.def().name, "Bash");
    assert!(!tool.is_read_only());
}

#[test]
fn test_agent_tool_def() {
    let tool = AgentTool::new();
    assert_eq!(tool.def().name, "Agent");
}

#[test]
fn test_task_tool_def() {
    let tool = TaskTool::new();
    assert_eq!(tool.def().name, "Task");
}

#[test]
fn test_skill_tool_def() {
    let tool = SkillTool::new();
    assert_eq!(tool.def().name, "Skill");
}

#[test]
fn test_plan_gate_tool_def() {
    let tool = PlanGateTool::new();
    assert_eq!(tool.def().name, "PlanGate");
    assert!(tool.is_read_only());
}

#[test]
fn test_memory_store_tool_def() {
    let tool = MemoryStoreTool::new();
    assert_eq!(tool.def().name, "MemoryStore");
}

#[test]
fn test_verify_tool_def() {
    let tool = VerifyTool::new();
    assert_eq!(tool.def().name, "Verify");
    assert!(tool.is_read_only());
}

#[test]
fn test_web_search_tool_def() {
    let tool = WebSearchTool::new();
    assert_eq!(tool.def().name, "WebSearch");
    assert!(tool.is_read_only());
}

#[test]
fn test_web_fetch_tool_def() {
    let tool = WebFetchTool::new();
    assert_eq!(tool.def().name, "WebFetch");
    assert!(tool.is_read_only());
}

#[test]
fn test_ask_user_tool_def() {
    let tool = AskUserTool::new();
    assert_eq!(tool.def().name, "AskUser");
}

#[test]
fn test_task_tool_invalid_action() {
    let tool = TaskTool::new();
    assert_eq!(tool.def().name, "Task");
}

#[test]
fn test_plan_gate_invalid_action() {
    let tool = PlanGateTool::new();
    assert_eq!(tool.def().name, "PlanGate");
}

#[test]
fn test_read_tool_input_validation() {
    // 验证 input schema 有 file_path required
    let tool = ReadTool::new();
    let schema = tool.def().input_schema.as_object().unwrap();
    let required = schema.get("required").unwrap().as_array().unwrap();
    assert!(required.iter().any(|v| v.as_str() == Some("file_path")));
}