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

/// Noop UsageSink（测试/精简部署用）
pub struct NoopUsageSink;
impl UsageSink for NoopUsageSink {
    fn report(&self, _usage: alfred_proto::Usage) {}
}