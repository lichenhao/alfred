//! Provider trait + ProviderRegistry + ProviderCtx
//!
//! Provider trait 是 alfred 与 LLM 提供商交互的核心接口。
//! 使用 `#[async_trait]` 宏以支持 `Arc<dyn Provider>` 动态分发。

use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use futures::stream::Stream;
use parking_lot::RwLock;
use tracing::Span;

use alfred_proto::{
    Credential, ModelDesc, ProviderCaps, ProviderError, ProviderRequest, StreamChunk,
};

use crate::error::UsageSink;

/// Provider trait — LLM 提供商接口
#[async_trait]
pub trait Provider: Send + Sync {
    /// 流式请求
    async fn stream(
        &self,
        req: &ProviderRequest,
        ctx: &ProviderCtx,
    ) -> Result<ProviderStream, ProviderError>;

    /// 声明能力
    fn capabilities(&self) -> ProviderCaps;

    /// 已注册模型列表
    fn models(&self) -> &[ModelDesc];
}

/// Provider 流（boxed Stream）
pub type ProviderStream =
    Pin<Box<dyn Stream<Item = Result<StreamChunk, ProviderError>> + Send>>;

/// Provider 调用上下文（per-call）
pub struct ProviderCtx {
    pub cancel: tokio_util::sync::CancellationToken,
    pub usage_sink: Arc<dyn UsageSink>,
    pub trace_span: Span,
}

/// Provider 注册表 — 按 provider id 路由
pub struct ProviderRegistry {
    providers: RwLock<Vec<Arc<dyn Provider>>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self {
            providers: RwLock::new(Vec::new()),
        }
    }

    pub fn register(&self, provider: Arc<dyn Provider>) {
        self.providers.write().push(provider);
    }

    /// 解析 model id → 找到服务该 model 的 provider
    pub fn resolve(&self, model_id: &str) -> Option<Arc<dyn Provider>> {
        self.providers
            .read()
            .iter()
            .find(|p| p.models().iter().any(|m| m.id == model_id))
            .cloned()
    }
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}