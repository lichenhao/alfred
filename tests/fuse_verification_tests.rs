//! Fuse 熔断机制验证测试
//!
//! 验证 ZeroGainTracker 在连续无信息增益时触发熔断。

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;

use integration_harness::*;
use scripted_provider::*;

use alfred_proto::AgentEvent;

// ═══════════════════════════════════════════════════════════════
// 场景 1：zero_gain fuse — 连续相同文本输出触发熔断
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn fuse_zero_gain_triggers_on_repeated_same_output() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    // LLM 连续调用同一工具但产出相同结果（无信息增益）
    // ZeroGainTracker max=3，第 3 次相同应触发熔断
    let file_path = tmp.path().join("fuse.rs").to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Read", serde_json::json!({
            "file_path": file_path
        })),
        ScriptedTurn::tool_call("tu-2", "Read", serde_json::json!({
            "file_path": file_path
        })),
        ScriptedTurn::tool_call("tu-3", "Read", serde_json::json!({
            "file_path": file_path
        })),
        ScriptedTurn::text("Done."),
    ]));

    // 先创建文件供读取
    std::fs::write(tmp.path().join("fuse.rs"), "fn fuse() {}\n").unwrap();

    let events = run_agent_loop(&env, provider, "Read the file repeatedly.").await;

    // 验证熔断被触发——应该有 Error 事件或提前结束
    let has_error = events.iter().any(|e| matches!(e, AgentEvent::Error { .. }));
    let has_done = events.iter().any(|e| matches!(e, AgentEvent::Done { .. }));

    // 如果 fuse_zero_gain 激活，应该有 Error 事件（熔断触发）
    // 或者至少不会消耗全部 4 个 turn（提前 Done）
    assert!(
        has_error || has_done,
        "should either error (fuse) or done, got {} events: {:?}",
        events.len(),
        events.iter().map(|e| e.type_name()).collect::<Vec<_>>()
    );

    // 验证 TraceEvent 中有 FuseTriggered 记录
    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();
    let fuse_events: Vec<_> = trace.iter()
        .filter(|t| t.event_type == "FuseTriggered")
        .collect();

    // 如果 fuse_zero_gain 被激活，应该有 zero_gain 的 FuseTriggered
    let has_zero_gain_fuse = fuse_events.iter().any(|t| {
        t.payload.get("fuse").and_then(|v| v.as_str()) == Some("zero_gain")
    });

    assert!(
        has_zero_gain_fuse,
        "FuseTriggered with zero_gain should be in trace, got {} fuse events: {:?}",
        fuse_events.len(),
        fuse_events.iter().map(|t| t.payload.clone()).collect::<Vec<_>>()
    );

    println!(
        "[fuse_zero_gain] events={} fuse_events={}",
        events.len(),
        fuse_events.len()
    );
}

// ═══════════════════════════════════════════════════════════════
// 场景 2：zero_gain fuse 不误触发——不同输出不熔断
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn fuse_zero_gain_does_not_trigger_on_different_output() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::text("First response."),
        ScriptedTurn::text("Second response."),
        ScriptedTurn::text("Third response."),
    ]));

    let events = run_agent_loop(&env, provider, "Generate different texts.").await;

    // 不应有 zero_gain fuse 触发
    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();
    let has_zero_gain_fuse = trace.iter().any(|t| {
        t.event_type == "FuseTriggered"
            && t.payload.get("fuse").and_then(|v| v.as_str()) == Some("zero_gain")
    });

    assert!(
        !has_zero_gain_fuse,
        "zero_gain fuse should NOT trigger on different outputs"
    );

    println!("[fuse_no_false_positive] events={}", events.len());
}