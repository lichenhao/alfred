//! UiSink trait + 交互面板协议

use async_trait::async_trait;

use alfred_proto::{AgentEvent, UiRequest, UiResponse};

/// UiSink trait — 事件推送 + 交互请求
#[async_trait]
pub trait UiSink: Send + Sync {
    /// 单向事件推送（不阻塞）
    async fn emit(&self, event: &AgentEvent);

    /// 统一交互入口（阻塞等待用户响应，带超时）
    async fn interact(&self, req: &UiRequest) -> UiResponse;
}

/// 交互面板超时配置（§6.13.9）
#[derive(Debug, Clone)]
pub struct UiTimeouts {
    pub permission_ask_ms: u64,
    pub user_question_ms: u64,
    pub plan_approval_ms: u64,
    pub verification_prompt_ms: u64,
    pub file_editor_ms: u64,
    pub custom_ms: Option<u64>,
}

impl Default for UiTimeouts {
    fn default() -> Self {
        Self {
            permission_ask_ms: 300_000,
            user_question_ms: 120_000,
            plan_approval_ms: 600_000,
            verification_prompt_ms: 300_000,
            file_editor_ms: 600_000,
            custom_ms: None,
        }
    }
}

/// NoopUiSink — 无 UI 的默认实现
/// emit 丢弃事件（headless 模式不需要 UI 推送），
/// interact 返回 Cancel（无用户可交互）
pub struct NoopUiSink;

#[async_trait]
impl UiSink for NoopUiSink {
    async fn emit(&self, _event: &AgentEvent) {}

    async fn interact(&self, _req: &UiRequest) -> UiResponse {
        UiResponse::Cancelled { reason: alfred_proto::CancelReason::Disconnected }
    }
}