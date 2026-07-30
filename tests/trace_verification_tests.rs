//! 全链路事件溯源验证测试
//!
//! 验证每个 AgentEvent 都对应一条 TraceEvent 写入 EventSink，
//! 日志回放能完整重建执行过程。
//! 这是所有后续 bug 验证的基础——通过日志确认链路完整性。

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;
use std::collections::HashSet;

use integration_harness::*;
use scripted_provider::*;

use alfred_core::EventSink;

// ═══════════════════════════════════════════════════════════════
// 场景 1：emit() 写入 EventSink — 全 variant 覆盖
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn trace_emit_writes_all_event_types_to_event_sink() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let file_path = tmp.path().join("test.rs").to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": file_path,
            "content": "fn hello() {}\n"
        })),
        ScriptedTurn::text("Done writing file."),
    ]));

    let events = run_agent_loop(&env, provider, "Write a test file.").await;

    // 从 EventSink 加载全部 TraceEvent
    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();
    assert!(!trace.is_empty(), "EventSink should have events");

    // 收集所有 TraceEvent 的 event_type
    let trace_types: HashSet<String> = trace.iter()
        .map(|e| e.event_type.clone())
        .collect();

    // 收集所有 AgentEvent 的 type_name
    let agent_types: HashSet<String> = events.iter()
        .map(|e| e.type_name().to_string())
        .collect();

    // 每个 AgentEvent 都应该有对应的 TraceEvent
    for agent_type in &agent_types {
        assert!(
            trace_types.contains(agent_type),
            "TraceEvent missing for AgentEvent type '{}' — emit() not writing to EventSink",
            agent_type
        );
    }

    // 验证关键事件类型存在
    assert!(trace_types.contains("LoopStarted"), "LoopStarted missing");
    assert!(trace_types.contains("ToolCall"), "ToolCall missing");
    assert!(trace_types.contains("ToolResult"), "ToolResult missing");
    assert!(trace_types.contains("MessageDelta"), "MessageDelta missing");
    assert!(trace_types.contains("Done"), "Done missing");

    println!(
        "[trace_all_types] trace_events={} agent_events={} types={:?}",
        trace.len(),
        events.len(),
        trace_types
    );
}

// ═══════════════════════════════════════════════════════════════
// 场景 2：TraceEvent 的 seq 与 AgentEvent 的 id 对齐
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn trace_seq_matches_agent_event_id() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::text("Hello world."),
    ]));

    let events = run_agent_loop(&env, provider, "Say hello.").await;

    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();

    // emit() 产生的 TraceEvent seq 应该与事件数量对应
    // LoopStarted, FuseTriggered, ToolDispatched, VerificationGate 是 trace_event() 直接写的
    // Hook* 事件也是 trace_event() 直接写的（非 emit 路径）
    let emit_traces: Vec<_> = trace.iter()
        .filter(|t| !matches!(t.event_type.as_str(),
            "LoopStarted" | "FuseTriggered" | "ToolDispatched" | "VerificationGate"
            | "HookBeforeToolCall" | "HookAfterToolCall" | "HookOnStop"
        ))
        .collect();

    // emit 产生的 trace 数量应该与 AgentEvent 数量一致
    assert_eq!(
        emit_traces.len(),
        events.len(),
        "emit() TraceEvent count ({}) should match AgentEvent count ({})",
        emit_traces.len(),
        events.len()
    );

    // seq 应单调递增
    for i in 1..emit_traces.len() {
        assert!(
            emit_traces[i].seq >= emit_traces[i-1].seq,
            "seq should be monotonically non-decreasing: seq[{}]={} < seq[{}]={}",
            i, emit_traces[i].seq, i-1, emit_traces[i-1].seq
        );
    }

    println!("[trace_seq] emit_traces={} agent_events={}", emit_traces.len(), events.len());
}

// ═══════════════════════════════════════════════════════════════
// 场景 3：TraceEvent payload 可反序列化回 AgentEvent
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn trace_payload_deserializes_to_agent_event() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::text("Hello."),
    ]));

    let _events = run_agent_loop(&env, provider, "Say hello.").await;

    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();

    // 验证每个 emit 产生的 TraceEvent 的 payload 可以反序列化为 AgentEvent
    for t in &trace {
        if matches!(t.event_type.as_str(),
            "LoopStarted" | "FuseTriggered" | "ToolDispatched" | "VerificationGate"
            | "HookBeforeToolCall" | "HookAfterToolCall" | "HookOnStop"
        ) {
            continue; // 这些是 trace_event() 直接写的，payload 不是 AgentEvent
        }
        let parsed: Result<alfred_proto::AgentEvent, _> =
            serde_json::from_value(t.payload.clone());
        assert!(
            parsed.is_ok(),
            "TraceEvent '{}' payload should deserialize to AgentEvent: {:?}",
            t.event_type,
            parsed.err()
        );
        let event = parsed.unwrap();
        assert_eq!(
            event.type_name(),
            t.event_type,
            "deserialized type_name mismatch for event_type={}",
            t.event_type
        );
    }

    println!("[trace_deserialize] all payloads valid");
}

// ═══════════════════════════════════════════════════════════════
// 场景 4：ToolCall → ToolResult 链路在日志中完整
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn trace_tool_call_result_chain_complete() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let file_path = tmp.path().join("chain.rs").to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": file_path,
            "content": "fn chain() {}\n"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let _events = run_agent_loop(&env, provider, "Write a file.").await;

    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();

    // 验证事件链：LoopStarted → ToolCall → ToolResult → MessageDelta → Done
    let types: Vec<&str> = trace.iter().map(|t| t.event_type.as_str()).collect();

    let loop_start = types.iter().position(|t| *t == "LoopStarted");
    assert!(loop_start.is_some(), "LoopStarted missing");
    let tool_call = types.iter().position(|t| *t == "ToolCall");
    assert!(tool_call.is_some(), "ToolCall missing");
    let tool_result = types.iter().position(|t| *t == "ToolResult");
    assert!(tool_result.is_some(), "ToolResult missing");
    let done = types.iter().position(|t| *t == "Done");
    assert!(done.is_some(), "Done missing");

    // 验证顺序
    assert!(
        tool_call.unwrap() < tool_result.unwrap(),
        "ToolCall must precede ToolResult in trace"
    );
    assert!(
        tool_result.unwrap() < done.unwrap(),
        "ToolResult must precede Done in trace"
    );

    // 验证 ToolDispatched 也存在（来自 trace_event() 直接调用）
    let tool_dispatched = types.iter().position(|t| *t == "ToolDispatched");
    assert!(tool_dispatched.is_some(), "ToolDispatched missing");

    println!("[trace_chain] types={:?}", types);
}