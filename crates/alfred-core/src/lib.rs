//! alfred-core — 核心引擎层 trait 体系 + AgentLoop 状态机
//!
//! 定义全部核心 trait，零 IO 实现。
//! 所有需要动态分发（`Arc<dyn Trait>`）的 core trait 使用 `#[async_trait]` 宏。
//! 详见 `docs/SPIKE_RESULTS.md`。

pub mod provider;
pub mod model;
pub mod tool;
pub mod capability;
pub mod session;
pub mod permission;
pub mod sandbox;
pub mod memory;
pub mod perception;
pub mod verification;
pub mod hook;
pub mod compactor;
pub mod ui;
pub mod mcp;
pub mod mcp_stdio;
pub mod fs;
pub mod shell;
pub mod exec_env;
pub mod agent_loop;
pub mod prompt;
pub mod event;
pub mod error;
pub mod injection;
pub mod fuse;
pub mod trace;
#[cfg(test)]
pub mod test_support;

// Re-export proto types for convenience
pub use alfred_proto::*;

// Re-export core types
pub use agent_loop::{AgentLoop, AgentStream, ContinuePoint, LoopOptions};
pub use capability::{Capabilities, ConfigSource, SubagentSpec};
pub use compactor::{Compactor, CompactError};
pub use exec_env::{ExecutionEnv, Platform};
pub use fs::{FileSystem, FileMetadata, FsError};
pub use hook::{Hook, HookRegistry, HookOutcome, StopOutcome, HookError};
pub use injection::{InjectionChannels, SteerRequest, QueueMode, SteerPropagation, InterruptionPoint};
pub use mcp::{McpRegistry, McpServerConfig, McpTransport, McpAuth, McpServerInfo, McpResource, McpError, EmptyMcpRegistry};
pub use mcp_stdio::StdioMcpRegistry;
pub use memory::{MemoryEngine, ProjectMemory, DocSection};
pub use model::{ModelCatalog, ModelRouter, ResolvedModel, ResolveOpts};
pub use perception::{PerceptionEngine, Symbol, SymbolKind, Location, Diagnostic, DiagnosticSeverity, AstTree, AstNode, DepGraph, DepNode, DepEdge, DepKind, CallGraph, CallNode, CallEdge, ProjectTree, ProjectTreeNode, ProjectNodeKind, LspStatus, NoopPerceptionEngine};
pub use permission::{PermissionEngine, PermissionMode};
pub use provider::{Provider, ProviderCtx, ProviderStream, ProviderRegistry};
pub use sandbox::{SandboxEngine, AccessMode, CommandSpec, SandboxProfile};
pub use session::{Session, SessionStore, SessionHandle, SessionFilter, Conversation, GoalSpec};
pub use shell::{Shell, ShellKind, ShellOpts, ShellOutput, ShellError};
pub use tool::{Tool, ToolRegistry, ToolUpdate};
pub use ui::{UiSink, UiTimeouts, NoopUiSink};
pub use verification::{VerificationEngine, AcceptanceCheck, CheckResult, VerificationAgent, NoopVerificationEngine};
pub use error::{UsageSink, NullUsageSink, AccumulatingUsageSink};
pub use fuse::{SameToolErrorTracker, ZeroGainTracker, CostBudgetGuard, MaxIterationsGuard};
pub use prompt::{PromptRegistry, PromptSection, PromptConfig, PromptCtx, sections::register_default_sections};
pub use trace::{EventSink, NullEventSink, TraceEvent, SpanContext, EventSource};