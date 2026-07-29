//! AgentEvent — 事件流统一类型（16 变体）

use serde::{Deserialize, Serialize};

use crate::error::ErrorClass;
use crate::memory::ScoredEntity;
use crate::tool::ToolCall;
use crate::usage::Usage;
use crate::verification::{Evidence, VerificationResult};

/// Agent 事件流统一类型（payload）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum AgentEvent {
    LoopStarted,
    LoopEnded,
    TurnStart { turn_index: u32 },
    TurnEnd { turn_index: u32 },
    UserMessageReceived { text: String },
    ToolCallStart { tool_name: String, tool_use_id: String },
    ToolCallEnd { tool_use_id: String, success: bool },
    MessageStart { role: crate::message::Role },
    MessageDelta { text: String },
    MessageStop,
    ToolCall(ToolCall),
    ToolResult(crate::tool::ToolResult),
    /// 交互面板即将弹出（通知，非请求响应——响应走 UiSink::interact）
    UiPending { panel: UiPanelKind },
    TaskStart { task_id: crate::task::TaskId },
    TaskProgress {
        task_id: crate::task::TaskId,
        update: String,
    },
    TaskDone { task_id: crate::task::TaskId },
    TaskFailed {
        task_id: crate::task::TaskId,
        error: String,
    },
    VerificationResult(VerificationResult),
    MemoryRecall { entries: Vec<ScoredEntity> },
    Usage(Usage),
    SteerInjected { text: String },
    InterruptProcessed { text: String },
    FollowUpStarted { text: String },
    ContinueResumed { interruption_point: String },
    /// 上下文压缩完成（projection-style：boundary 前进）
    ContextCompacted { new_boundary: u64 },
    Error {
        class: ErrorClass,
        message: String,
        context: serde_json::Value,
    },
    Done { evidence: Option<Vec<Evidence>> },
}

/// 事件信封 — 包裹 AgentEvent 提供关联元数据
/// SSE 消费者通过 id/turn_index/trace_id 关联事件流。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EventEnvelope {
    /// 单调递增事件 id
    pub id: u64,
    /// 当前 turn 序号
    pub turn_index: u32,
    /// run 级 trace id（同一 AgentLoop::run 共享）
    pub trace_id: String,
    /// 事件时间戳（UTC）
    pub timestamp: chrono::DateTime<chrono::Utc>,
    /// payload 类型名（"MessageDelta" / "ToolCall" / ...）
    pub r#type: String,
    /// 实际事件 payload
    pub payload: AgentEvent,
}

impl EventEnvelope {
    /// 从 payload 构造信封，填充 type 字段
    pub fn new(payload: AgentEvent, id: u64, turn_index: u32, trace_id: String) -> Self {
        let r#type = payload.type_name().to_string();
        Self {
            id,
            turn_index,
            trace_id,
            timestamp: chrono::Utc::now(),
            r#type,
            payload,
        }
    }

    /// payload 类型名（与 enum variant 同名）
    pub fn type_name(&self) -> &str {
        self.payload.type_name()
    }
}

impl AgentEvent {
    /// 返回 variant 类型名
    pub fn type_name(&self) -> &'static str {
        match self {
            AgentEvent::LoopStarted => "LoopStarted",
            AgentEvent::LoopEnded => "LoopEnded",
            AgentEvent::TurnStart { .. } => "TurnStart",
            AgentEvent::TurnEnd { .. } => "TurnEnd",
            AgentEvent::UserMessageReceived { .. } => "UserMessageReceived",
            AgentEvent::ToolCallStart { .. } => "ToolCallStart",
            AgentEvent::ToolCallEnd { .. } => "ToolCallEnd",
            AgentEvent::MessageStart { .. } => "MessageStart",
            AgentEvent::MessageDelta { .. } => "MessageDelta",
            AgentEvent::MessageStop => "MessageStop",
            AgentEvent::ToolCall(_) => "ToolCall",
            AgentEvent::ToolResult(_) => "ToolResult",
            AgentEvent::UiPending { .. } => "UiPending",
            AgentEvent::TaskStart { .. } => "TaskStart",
            AgentEvent::TaskProgress { .. } => "TaskProgress",
            AgentEvent::TaskDone { .. } => "TaskDone",
            AgentEvent::TaskFailed { .. } => "TaskFailed",
            AgentEvent::VerificationResult(_) => "VerificationResult",
            AgentEvent::MemoryRecall { .. } => "MemoryRecall",
            AgentEvent::Usage(_) => "Usage",
            AgentEvent::SteerInjected { .. } => "SteerInjected",
            AgentEvent::InterruptProcessed { .. } => "InterruptProcessed",
            AgentEvent::FollowUpStarted { .. } => "FollowUpStarted",
            AgentEvent::ContinueResumed { .. } => "ContinueResumed",
            AgentEvent::ContextCompacted { .. } => "ContextCompacted",
            AgentEvent::Error { .. } => "Error",
            AgentEvent::Done { .. } => "Done",
        }
    }
}

/// 交互面板类型标识（用于 UiPending 事件通知）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum UiPanelKind {
    PermissionAsk,
    UserQuestion,
    PlanApproval,
    VerificationPrompt,
    FileEditor,
    Custom(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_event_envelope_new() {
        let payload = AgentEvent::MessageDelta { text: "hello".to_string() };
        let env = EventEnvelope::new(payload, 42, 3, "trace-abc".to_string());
        assert_eq!(env.id, 42);
        assert_eq!(env.turn_index, 3);
        assert_eq!(env.trace_id, "trace-abc");
        assert_eq!(env.r#type, "MessageDelta");
        assert!(matches!(env.payload, AgentEvent::MessageDelta { .. }));
    }

    #[test]
    fn test_event_type_name() {
        assert_eq!(AgentEvent::MessageStop.type_name(), "MessageStop");
        assert_eq!(
            AgentEvent::Done { evidence: None }.type_name(),
            "Done"
        );
        assert_eq!(
            AgentEvent::SteerInjected { text: "x".into() }.type_name(),
            "SteerInjected"
        );
    }

    #[test]
    fn test_envelope_serde_roundtrip() {
        let payload = AgentEvent::Done { evidence: None };
        let env = EventEnvelope::new(payload, 1, 0, "t".to_string());
        let json = serde_json::to_string(&env).unwrap();
        let de: EventEnvelope = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, 1);
        assert_eq!(de.r#type, "Done");
        assert!(matches!(de.payload, AgentEvent::Done { .. }));
    }
}