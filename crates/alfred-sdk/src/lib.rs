//! alfred-sdk — 嵌入式 SDK facade
//!
//! 单一入口 re-export 全部 crate + AlfredBuilder 链式构造

pub mod builder;

// ═══ Facade re-exports ═══

/// proto 层：全部共享类型
pub use alfred_proto;

/// core 层：trait + AgentLoop + Capabilities
pub use alfred_core;

/// config 层：ConfigEngine
pub use alfred_config;

/// infra 层：Provider/SessionStore/NetClient
pub use alfred_infra;

/// tools 层：内置工具集
pub use alfred_tools;

/// permission 层
pub use alfred_permission;

/// sandbox 层
pub use alfred_sandbox;

/// memory 层
pub use alfred_memory;

/// perception 层
pub use alfred_perception;

/// verification 层
pub use alfred_verification;

// ═══ 常用类型快捷 re-export ═══

pub use alfred_core::{
    AgentLoop, AgentStream, Capabilities, ConfigSource, Session, SessionStore,
    SessionHandle, Conversation, Provider, ProviderCtx, ProviderStream,
    Tool, ToolRegistry, ToolUpdate, FileSystem, Shell, ExecutionEnv,
    PermissionEngine, SandboxEngine, MemoryEngine, PerceptionEngine,
    VerificationEngine, McpRegistry, HookRegistry, Compactor,
    UiSink, UiTimeouts, LoopOptions, ContinuePoint,
    ModelCatalog, ModelRouter, ResolvedModel,
    InjectionChannels, PromptRegistry,
    SameToolErrorTracker, ZeroGainTracker, CostBudgetGuard, MaxIterationsGuard,
    UsageSink,
};

pub use alfred_proto::{
    AgentEvent, Message, Role, ContentBlock, SessionId, SessionMeta,
    ToolDefinition, ToolInput, ToolResult, ToolError, ToolCall,
    ProviderRequest, ProviderError, StreamChunk, StopReason,
    Credential, Usage, ModelDesc, ModelTier, ModelCaps, Pricing,
    ThinkingParams, ThinkingFormat, ThinkingLevel, ThinkingSpec,
    PermissionRequest, PermissionDecision, PermissionScope,
    UiRequest, UiResponse, CancelReason,
    AcceptanceSpec, VerificationResult, Evidence,
    TaskId, TaskNode, TaskStatus, DagId,
};

pub use alfred_infra::{AnthropicProvider, SqliteSessionStore, NetClient, NetScheduler};

pub use alfred_tools::{
    ReadTool, WriteTool, EditTool, GlobTool, GrepTool,
    BashTool, AgentTool, TaskTool, SkillTool,
    PlanGateTool, MemoryStoreTool, VerifyTool, WebSearchTool, WebFetchTool, AskUserTool,
};

pub use builder::{AlfredBuilder, Alfred, AlfredConfig};