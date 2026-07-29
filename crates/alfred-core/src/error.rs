//! Error — re-export proto errors + core 特有错误

pub use alfred_proto::{
    Backoff, ConfigError, ErrorClass, ErrorKind, MemoryError, NetworkError, OverflowStrategy,
    PerceptionError, PermissionError, ProviderError, SandboxError, SessionError,
    StreamingFallback, TokensStrategy, ToolError, VerificationError,
};

/// UsageSink trait — token 用量累积器
pub trait UsageSink: Send + Sync {
    fn report(&self, usage: alfred_proto::Usage);
}

/// NullUsageSink — 不记录 usage 数据的接收器
/// 丢弃 usage 是真实语义（精简部署不追踪成本），非跳过逻辑
pub struct NullUsageSink;
impl UsageSink for NullUsageSink {
    fn report(&self, _usage: alfred_proto::Usage) {}
}