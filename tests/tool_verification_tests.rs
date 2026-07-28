//! AgentTool + SkillTool 验证测试

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;

use integration_harness::*;
use scripted_provider::*;

use alfred_proto::AgentEvent;

// ═══════════════════════════════════════════════════════════════
// 场景 1：SkillTool 从文件系统加载 SKILL.md
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn skill_tool_loads_skill_md_from_filesystem() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 创建 skill 定义文件
    let skill_dir = tmp.path().join(".alfred/skills/test-skill");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "# Test Skill\n\nThis is a test skill definition.\n\n## Steps\n1. Do something\n2. Do more",
    ).unwrap();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Skill", serde_json::json!({
            "skill": "test-skill",
            "args": "test args"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Run the test skill.").await;

    // 验证工具结果包含 skill 内容
    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e {
            AgentEvent::ToolResult(r) => Some(r),
            _ => None,
        })
        .collect();

    assert!(!tool_results.is_empty(), "should have tool result");

    let output: String = tool_results[0].content.iter()
        .filter_map(|b| match b {
            alfred_proto::ContentBlock::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");

    assert!(
        output.contains("Test Skill") || output.contains("test skill definition"),
        "skill output should contain loaded content, got: {}",
        &output[..200.min(output.len())]
    );

    println!("[skill_loaded] output_len={}", output.len());
}

// ═══════════════════════════════════════════════════════════════
// 场景 2：SkillTool 对不存在的 skill 返回提示
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn skill_tool_returns_not_found_for_missing_skill() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Skill", serde_json::json!({
            "skill": "nonexistent-skill"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Run nonexistent skill.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e {
            AgentEvent::ToolResult(r) => Some(r),
            _ => None,
        })
        .collect();

    let output: String = tool_results[0].content.iter()
        .filter_map(|b| match b {
            alfred_proto::ContentBlock::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");

    assert!(
        output.contains("not found"),
        "should report skill not found, got: {}",
        &output[..200.min(output.len())]
    );

    println!("[skill_not_found] output={}", &output[..100.min(output.len())]);
}

// ═══════════════════════════════════════════════════════════════
// 场景 3：AgentTool 无依赖时降级为任务描述
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn agent_tool_without_deps_returns_task_description() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // AgentTool::new() 无依赖——降级模式
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Agent", serde_json::json!({
            "description": "Research codebase",
            "prompt": "Find all TODO comments",
            "model": "sonnet"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Delegate a task.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e {
            AgentEvent::ToolResult(r) => Some(r),
            _ => None,
        })
        .collect();

    assert!(!tool_results.is_empty(), "should have tool result");
    assert!(!tool_results[0].is_error, "should not error");

    let output: String = tool_results[0].content.iter()
        .filter_map(|b| match b {
            alfred_proto::ContentBlock::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");

    assert!(
        output.contains("agent delegation") || output.contains("Research codebase"),
        "should contain delegation info, got: {}",
        &output[..200.min(output.len())]
    );

    println!("[agent_degraded] output_len={}", output.len());
}