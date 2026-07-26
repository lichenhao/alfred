//! AgentEvent — 事件流统一类型（16 变体）

use serde::{Deserialize, Serialize};

use crate::error::ErrorClass;
use crate::memory::ScoredEntity;
use crate::tool::ToolCall;
use crate::usage::Usage;
use crate::verification::{Evidence, VerificationResult};

/// Agent 事件流统一类型
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum AgentEvent {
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