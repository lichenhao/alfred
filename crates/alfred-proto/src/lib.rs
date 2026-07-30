//! alfred-proto — 纯类型定义层（零 IO、零逻辑）
//!
//! 所有跨 crate 共享的数据结构在此定义。不含任何 trait 方法、impl 块或 IO 依赖。
//! 序列化：serde (JSON 边界) + bincode (持久化)。

pub mod message;
pub mod event;
pub mod tool;
pub mod permission;
pub mod ui;
pub mod session;
pub mod usage;
pub mod stream;
pub mod model;
pub mod error;
pub mod task;
pub mod memory;
pub mod verification;
pub mod provider;

pub use message::{ContentBlock, Message, MessageMetadata, Role};
pub use event::{AgentEvent, EventEnvelope, UiPanelKind};
pub use tool::{
    CacheScope, PerceptionCategory, ToolCall, ToolDefinition, ToolInput, ToolMetadata,
    ToolResult, ToolUpdate,
};
pub use permission::{
    PermissionAction, PermissionDecision, PermissionOption, PermissionRequest,
    PermissionResponse, PermissionRule, PermissionScope, RiskLevel,
};
pub use ui::{
    CancelReason, CustomUiRequest, EditorResponse, EvidenceSummary, FileEditorRequest,
    PlanAction, PlanApprovalOption, PlanApprovalRequest, PlanApprovalResponse, PlanStepSummary,
    Question, QuestionAnswer, QuestionOption, QuestionResponse, UiRequest, UiResponse,
    UserQuestionRequest, VerificationAction, VerificationOption, VerificationPromptRequest,
    VerificationResponse, PermissionAskRequest,
};
pub use session::{SessionConfig, SessionId, SessionMeta, SessionMode, SessionModeSnapshot, SuspendInfo, PartialState};
pub use usage::{TokenBudget, Usage};
pub use stream::{CacheBreakpoint, StopReason, StreamChunk};
pub use model::{
    Complexity, ComplexityAssessor, ComplexityRule, ComplexityRouting, ModelCaps, ModelDesc,
    ModelTier, Pricing, RouterConfig, SubagentModelPolicy, TaskCategory, ThinkingFormat,
    ThinkingLevel, ThinkingLevelMap, ThinkingParams, ThinkingSpec,
};
pub use error::{
    Backoff, ConfigError, ErrorClass, ErrorKind, MemoryError, NetworkError, OverflowStrategy,
    PerceptionError, PermissionError, ProviderError, SandboxError, SessionError,
    StreamingFallback, TokensStrategy, ToolError, VerificationError,
};
pub use task::{
    CommittedPlan, DagId, PlanStep, ProposedPlan, TaskId, TaskNode, TaskStatus,
};
pub use memory::{
    EntityKind, ExportScope, KgQuery, KgResult, MemoryEntry, MemoryEntity, MemoryId, MemoryKind,
    MemoryLevel, MemoryRelation, RecallScope, ScoredEntity, RelationKind,
};
pub use verification::{
    AcceptanceSpec, ArtifactRef, Criterion, Evidence, JudgeConfig,
    VerificationRequest, VerificationResult,
};
pub use provider::{Credential, ProviderCaps, ProviderContent, ProviderMessage, ProviderRequest, ToolChoice};