//! Error 类型 — 分层错误分类

use serde::{Deserialize, Serialize};

/// 顶层错误类型
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ErrorKind {
    Provider(ProviderError),
    Tool(ToolError),
    Session(SessionError),
    Permission(PermissionError),
    Sandbox(SandboxError),
    Memory(MemoryError),
    Perception(PerceptionError),
    Verification(VerificationError),
    Config(ConfigError),
    Network(NetworkError),
    Internal(String),
}

/// 错误分类（驱动 §12 错误恢复策略）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ErrorClass {
    Retryable { backoff: Backoff, max_retries: u32 },
    ContextOverflow { strategy: OverflowStrategy },
    MaxOutputTokens { strategy: TokensStrategy },
    FallbackModel { target: String },
    StreamingFailure { fallback: StreamingFallback },
    Irreversible,
    NeedsUserIntervention,
}

/// 退避策略
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Backoff {
    Exponential { base_ms: u64, cap_ms: u64 },
    Fixed(u64),
    Immediate,
}

/// 上下文溢出策略
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum OverflowStrategy {
    Compact,
    SwitchModel,
    Fail,
}

/// 最大输出 token 策略
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum TokensStrategy {
    Continue,
    Truncate,
    Fail,
}

/// 流式失败降级策略
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum StreamingFallback {
    Retry,
    NonStreaming,
    Fail,
}

// ═══════════════════════════════════════════════════════════════
// 子错误类型（具体变体见下方各 enum 定义）
// ═══════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ProviderError {
    ModelNotFound(String),
    RateLimit { retry_after_ms: Option<u64> },
    InvalidRequest(String),
    AuthenticationFailed,
    ServerError { status: u16, message: String },
    NetworkFailure(String),
    StreamError(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ToolError {
    NotFound(String),
    InvalidInput(String),
    ExecutionFailed(String),
    Timeout,
    PermissionDenied(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum SessionError {
    NotFound(crate::session::SessionId),
    Corrupted(String),
    IoError(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PermissionError {
    Denied(String),
    RuleConflict(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum SandboxError {
    PathViolation(String),
    CommandBlocked(String),
    NetworkBlocked(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum MemoryError {
    StoreFailure(String),
    QueryFailure(String),
    NotFound(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PerceptionError {
    LspUnavailable,
    ParseError(String),
    NotFound(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum VerificationError {
    CheckFailed(String),
    JudgeError(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ConfigError {
    ParseError(String),
    MigrationFailed(String),
    MissingField(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum NetworkError {
    ConnectionFailed(String),
    Timeout,
    DnsFailure(String),
    TlsError(String),
}