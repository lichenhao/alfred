//! Hook 系统验证测试
//!
//! 验证 AgentLoop 在生命周期关键点调用 Hook：
//! - before_tool_call / after_tool_call：工具分发前后
//! - on_event：每个 AgentEvent
//! - on_stop：停止时

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use async_trait::async_trait;

use integration_harness::*;
use scripted_provider::*;

use alfred_core::{Capabilities, Hook, HookError, HookOutcome, StopOutcome};
use alfred_proto::{AgentEvent, Message, StopReason, ToolCall, ToolResult};

/// 计数 Hook — 记录每个生命周期方法被调用的次数
struct CountingHook {
    before_tool: AtomicU32,
    after_tool: AtomicU32,
    on_event: AtomicU32,
    on_stop: AtomicU32,
    before_message: AtomicU32,
    after_message: AtomicU32,
}

impl CountingHook {
    fn new() -> Self {
        Self {
            before_tool: AtomicU32::new(0),
            after_tool: AtomicU32::new(0),
            on_event: AtomicU32::new(0),
            on_stop: AtomicU32::new(0),
            before_message: AtomicU32::new(0),
            after_message: AtomicU32::new(0),
        }
    }
}

#[async_trait]
impl Hook for CountingHook {
    async fn before_tool_call(
        &self,
        _call: &mut ToolCall,
        _caps: &Capabilities,
    ) -> Result<HookOutcome, HookError> {
        self.before_tool.fetch_add(1, Ordering::Relaxed);
        Ok(HookOutcome::Continue)
    }

    async fn after_tool_call(
        &self,
        _call: &ToolCall,
        _result: &mut ToolResult,
        _caps: &Capabilities,
    ) -> Result<HookOutcome, HookError> {
        self.after_tool.fetch_add(1, Ordering::Relaxed);
        Ok(HookOutcome::Continue)
    }

    async fn before_message(
        &self,
        _msg: &mut Message,
        _caps: &Capabilities,
    ) -> Result<HookOutcome, HookError> {
        self.before_message.fetch_add(1, Ordering::Relaxed);
        Ok(HookOutcome::Continue)
    }

    async fn after_message(
        &self,
        _msg: &Message,
        _caps: &Capabilities,
    ) -> Result<HookOutcome, HookError> {
        self.after_message.fetch_add(1, Ordering::Relaxed);
        Ok(HookOutcome::Continue)
    }

    async fn on_event(&self, _event: &AgentEvent, _caps: &Capabilities) -> Result<(), HookError> {
        self.on_event.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    async fn on_stop(
        &self,
        _reason: &StopReason,
        _caps: &Capabilities,
    ) -> Result<StopOutcome, HookError> {
        self.on_stop.fetch_add(1, Ordering::Relaxed);
        Ok(StopOutcome::Allow)
    }
}

// ═══════════════════════════════════════════════════════════════
// 场景 1：before_tool_call / after_tool_call 被调用
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn hook_before_after_tool_call_invoked() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let hook = Arc::new(CountingHook::new());
    env.caps.hooks.register(hook.clone());

    let file_path = tmp.path().join("hook_test.rs").to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": file_path,
            "content": "fn test() {}\n"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let _events = run_agent_loop(&env, provider, "Write a file.").await;

    assert!(
        hook.before_tool.load(Ordering::Relaxed) >= 1,
        "before_tool_call should be called at least once, got: {}",
        hook.before_tool.load(Ordering::Relaxed)
    );
    assert!(
        hook.after_tool.load(Ordering::Relaxed) >= 1,
        "after_tool_call should be called at least once, got: {}",
        hook.after_tool.load(Ordering::Relaxed)
    );

    println!(
        "[hook_tool] before={} after={}",
        hook.before_tool.load(Ordering::Relaxed),
        hook.after_tool.load(Ordering::Relaxed)
    );
}

// ═══════════════════════════════════════════════════════════════
// 场景 2：on_event 对每个 AgentEvent 被调用
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn hook_on_event_invoked_for_every_event() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let hook = Arc::new(CountingHook::new());
    env.caps.hooks.register(hook.clone());

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::text("Hello world."),
    ]));

    let events = run_agent_loop(&env, provider, "Say hello.").await;

    assert!(
        hook.on_event.load(Ordering::Relaxed) >= events.len() as u32,
        "on_event should be called for every AgentEvent ({}), got: {}",
        events.len(),
        hook.on_event.load(Ordering::Relaxed)
    );

    println!(
        "[hook_on_event] events={} on_event_calls={}",
        events.len(),
        hook.on_event.load(Ordering::Relaxed)
    );
}

// ═══════════════════════════════════════════════════════════════
// 场景 3：on_stop 在 AgentLoop 停止时被调用
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn hook_on_stop_invoked_on_end_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let hook = Arc::new(CountingHook::new());
    env.caps.hooks.register(hook.clone());

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::text("Done."),
    ]));

    let _events = run_agent_loop(&env, provider, "Say done.").await;

    assert!(
        hook.on_stop.load(Ordering::Relaxed) >= 1,
        "on_stop should be called at least once, got: {}",
        hook.on_stop.load(Ordering::Relaxed)
    );

    println!(
        "[hook_on_stop] on_stop_calls={}",
        hook.on_stop.load(Ordering::Relaxed)
    );
}

// ═══════════════════════════════════════════════════════════════
// 场景 4：hook 通过日志验证——TraceEvent 中有 hook 调用记录
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn hook_invocations_logged_in_event_sink() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let hook = Arc::new(CountingHook::new());
    env.caps.hooks.register(hook.clone());

    let file_path = tmp.path().join("logged.rs").to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": file_path,
            "content": "fn logged() {}\n"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let _events = run_agent_loop(&env, provider, "Write a file.").await;

    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();

    // 验证 TraceEvent 中有 HookInvoked 类型
    let hook_events: Vec<_> = trace.iter()
        .filter(|t| t.event_type.starts_with("Hook"))
        .collect();

    assert!(
        !hook_events.is_empty(),
        "TraceEvent should contain Hook* events, got 0 out of {} total events",
        trace.len()
    );

    // 验证有 before_tool_call 和 after_tool_call 的记录
    let has_before = hook_events.iter().any(|t| t.event_type == "HookBeforeToolCall");
    let has_after = hook_events.iter().any(|t| t.event_type == "HookAfterToolCall");
    assert!(has_before, "HookBeforeToolCall trace event missing");
    assert!(has_after, "HookAfterToolCall trace event missing");

    println!(
        "[hook_logged] hook_traces={} before={} after={}",
        hook_events.len(),
        has_before, has_after
    );
}