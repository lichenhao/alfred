//! EventSink — 事件溯源 trait（可观测/可重放用途）
//!
//! 借鉴 metacodes 的 trace 设计 + claude-code 的 span 平衡契约。
//! trait 定义在 core（无 IO 依赖），SQLite 实现在 alfred-infra。
//! 数据恢复不由 EventSink 负责（由各 crate 的 SQLite 状态表保证），
//! EventSink 仅记录事件序列用于可观测/可重放/黑盒测试。


use serde::{Deserialize, Serialize};

/// 事件溯源 sink — append-only 事件 log
pub trait EventSink: Send + Sync {
    /// 追加事件（WAL 语义：写入成功后才执行业务逻辑）
    fn append(&self, event: TraceEvent);

    /// 开始一个 span，返回 span_id
    fn enter_span(&self, span: SpanContext) -> String;

    /// 结束一个 span
    fn exit_span(&self, span_id: &str);

    /// 当前 trace_id
    fn current_trace_id(&self) -> &str;
}

/// 事件来源（触发点）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventSource {
    Startup,
    Watcher,
    Manual,
    AgentQuery,
    AgentLoop,
    Steer,
    Interrupt,
    FollowUp,
    Continue,
    Swarm,
    Server,
}

impl EventSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            EventSource::Startup => "startup",
            EventSource::Watcher => "watcher",
            EventSource::Manual => "manual",
            EventSource::AgentQuery => "agent_query",
            EventSource::AgentLoop => "agent_loop",
            EventSource::Steer => "steer",
            EventSource::Interrupt => "interrupt",
            EventSource::FollowUp => "followup",
            EventSource::Continue => "continue",
            EventSource::Swarm => "swarm",
            EventSource::Server => "server",
        }
    }
}

/// Span 上下文
#[derive(Debug, Clone)]
pub struct SpanContext {
    pub trace_id: String,
    pub parent_span_id: Option<String>,
    pub source: EventSource,
    pub span_type: String,
}

/// 结构化事件（落盘到 SQLite events 表）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEvent {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub source: String,
    pub crate_name: String,
    pub event_type: String,
    pub payload: serde_json::Value,
    pub seq: u64,
}

/// NullEventSink — 不落盘的事件接收器（精简部署用）
/// 丢弃所有事件是真实语义（用户选择不持久化 trace），非跳过逻辑
pub struct NullEventSink {
    trace_id: String,
}

impl NullEventSink {
    pub fn new() -> Self {
        Self {
            trace_id: uuid::Uuid::new_v4().to_string(),
        }
    }

    pub fn with_trace_id(trace_id: String) -> Self {
        Self { trace_id }
    }
}

impl Default for NullEventSink {
    fn default() -> Self {
        Self::new()
    }
}

impl EventSink for NullEventSink {
    fn append(&self, _event: TraceEvent) {}

    fn enter_span(&self, _span: SpanContext) -> String {
        uuid::Uuid::new_v4().to_string()
    }

    fn exit_span(&self, _span_id: &str) {}

    fn current_trace_id(&self) -> &str {
        &self.trace_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_noop_event_sink() {
        let sink = NullEventSink::with_trace_id("test-trace".to_string());
        assert_eq!(sink.current_trace_id(), "test-trace");

        let event = TraceEvent {
            trace_id: "test-trace".to_string(),
            span_id: "span-1".to_string(),
            parent_span_id: None,
            source: "agent_loop".to_string(),
            crate_name: "alfred-core".to_string(),
            event_type: "LoopStarted".to_string(),
            payload: serde_json::json!({}),
            seq: 1,
        };
        // 不应 panic
        sink.append(event);
    }

    #[test]
    fn test_event_source_as_str() {
        assert_eq!(EventSource::AgentLoop.as_str(), "agent_loop");
        assert_eq!(EventSource::Startup.as_str(), "startup");
        assert_eq!(EventSource::Swarm.as_str(), "swarm");
    }

    #[test]
    fn test_span_context() {
        let ctx = SpanContext {
            trace_id: "t1".to_string(),
            parent_span_id: None,
            source: EventSource::AgentLoop,
            span_type: "turn".to_string(),
        };
        assert_eq!(ctx.trace_id, "t1");
        assert!(ctx.parent_span_id.is_none());
    }
}