//! Error — re-export proto errors + core 特有错误

pub use alfred_proto::{
    Backoff, ConfigError, ErrorClass, ErrorKind, MemoryError, NetworkError, OverflowStrategy,
    PerceptionError, PermissionError, ProviderError, SandboxError, SessionError,
    StreamingFallback, TokensStrategy, ToolError, VerificationError,
};

use std::sync::atomic::{AtomicU64, Ordering};

/// UsageSink trait — token 用量累积器
pub trait UsageSink: Send + Sync {
    fn report(&self, usage: alfred_proto::Usage);
}

/// AccumulatingUsageSink — 真实累积 usage 的 sink
/// 收集 input/output/cache token 并暴露查询接口
pub struct AccumulatingUsageSink {
    input_tokens: AtomicU64,
    output_tokens: AtomicU64,
    cache_read_tokens: AtomicU64,
    cache_write_tokens: AtomicU64,
    cost_usd: AtomicU64, // micro-USD
}

impl AccumulatingUsageSink {
    pub fn new() -> Self {
        Self {
            input_tokens: AtomicU64::new(0),
            output_tokens: AtomicU64::new(0),
            cache_read_tokens: AtomicU64::new(0),
            cache_write_tokens: AtomicU64::new(0),
            cost_usd: AtomicU64::new(0),
        }
    }

    pub fn total_input(&self) -> u64 {
        self.input_tokens.load(Ordering::Relaxed)
    }
    pub fn total_output(&self) -> u64 {
        self.output_tokens.load(Ordering::Relaxed)
    }
    pub fn total_cost_usd(&self) -> f64 {
        self.cost_usd.load(Ordering::Relaxed) as f64 / 1_000_000.0
    }
}

impl Default for AccumulatingUsageSink {
    fn default() -> Self {
        Self::new()
    }
}

impl UsageSink for AccumulatingUsageSink {
    fn report(&self, usage: alfred_proto::Usage) {
        self.input_tokens.fetch_add(usage.input_tokens as u64, Ordering::Relaxed);
        self.output_tokens.fetch_add(usage.output_tokens as u64, Ordering::Relaxed);
        self.cache_read_tokens.fetch_add(usage.cache_read_tokens as u64, Ordering::Relaxed);
        self.cache_write_tokens.fetch_add(usage.cache_write_tokens as u64, Ordering::Relaxed);
        self.cost_usd.fetch_add((usage.cost_usd * 1_000_000.0) as u64, Ordering::Relaxed);
    }
}

/// NullUsageSink — 不记录 usage 数据的接收器（测试用）
pub struct NullUsageSink;
impl UsageSink for NullUsageSink {
    fn report(&self, _usage: alfred_proto::Usage) {}
}