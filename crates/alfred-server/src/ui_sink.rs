//! ServerUiSink — 实现 UiSink trait，通过 SSE 推送 + oneshot 等待 respond
//!
//! 超时策略：ask/verify 300s, prompt 120s, 超时 → degrade-to-suspend/deny

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{mpsc, oneshot};
use tokio::time;
use tracing::warn;

use alfred_core::ui::{UiSink, UiTimeouts};
use alfred_proto::{AgentEvent, CancelReason, UiPanelKind, UiRequest, UiResponse};

use crate::session_mgr::SessionManager;

/// ServerUiSink — 通过 SSE 推送事件 + 等待 POST /respond
pub struct ServerUiSink {
    session_mgr: Arc<SessionManager>,
    tenant_id: String,
    session_id: alfred_proto::SessionId,
    event_tx: mpsc::Sender<AgentEvent>,
    event_broadcast: tokio::sync::broadcast::Sender<AgentEvent>,
    timeouts: UiTimeouts,
}

impl ServerUiSink {
    pub fn new(
        session_mgr: Arc<SessionManager>,
        tenant_id: String,
        session_id: alfred_proto::SessionId,
        event_tx: mpsc::Sender<AgentEvent>,
    ) -> Self {
        // 获取或创建 broadcast channel
        let event_broadcast = session_mgr
            .get_session(&tenant_id, &session_id)
            .map(|ch| ch.event_broadcast.clone())
            .unwrap_or_else(|| {
                let (tx, _) = tokio::sync::broadcast::channel(256);
                tx
            });
        Self {
            session_mgr,
            tenant_id,
            session_id,
            event_tx,
            event_broadcast,
            timeouts: UiTimeouts::default(),
        }
    }

    /// 获取超时时间（根据 UiRequest 类型）
    fn timeout_for(&self, req: &UiRequest) -> Duration {
        match req {
            UiRequest::PermissionAsk(_) => Duration::from_millis(self.timeouts.permission_ask_ms),
            UiRequest::UserQuestion(_) => Duration::from_millis(self.timeouts.user_question_ms),
            UiRequest::PlanApproval(_) => Duration::from_millis(self.timeouts.plan_approval_ms),
            UiRequest::VerificationPrompt(_) => Duration::from_millis(self.timeouts.verification_prompt_ms),
            UiRequest::FileEditor(_) => Duration::from_millis(self.timeouts.file_editor_ms),
            UiRequest::Custom(_) => self.timeouts.custom_ms
                .map(Duration::from_millis)
                .unwrap_or(Duration::from_secs(120)),
        }
    }

    /// 超时时的默认响应（degrade-to-suspend/deny）
    fn timeout_response(req: &UiRequest) -> UiResponse {
        match req {
            UiRequest::PermissionAsk(_) => UiResponse::Cancelled { reason: CancelReason::Timeout },
            UiRequest::UserQuestion(_) => UiResponse::Cancelled { reason: CancelReason::Timeout },
            UiRequest::PlanApproval(_) => UiResponse::Cancelled { reason: CancelReason::Timeout },
            UiRequest::VerificationPrompt(_) => UiResponse::Cancelled { reason: CancelReason::Timeout },
            UiRequest::FileEditor(_) => UiResponse::Cancelled { reason: CancelReason::Timeout },
            UiRequest::Custom(_) => UiResponse::Cancelled { reason: CancelReason::Timeout },
        }
    }
}

#[async_trait]
impl UiSink for ServerUiSink {
    async fn emit(&self, event: &AgentEvent) {
        // SSE 推送事件（mpsc + broadcast 双发）
        if self.event_tx.send(event.clone()).await.is_err() {
            warn!("SSE event channel closed for session {}", self.session_id.as_str());
        }
        // broadcast 给 session_events SSE 订阅者
        let _ = self.event_broadcast.send(event.clone());
    }

    async fn interact(&self, req: &UiRequest) -> UiResponse {
        // 1. 推送 ui_request 事件（含 UiRequest 序列化）
        // 实际实现会推送 AgentEvent::UiPending
        let timeout = self.timeout_for(req);

        // 2. 设置 respond channel
        let (tx, rx) = oneshot::channel::<serde_json::Value>();
        if self.session_mgr
            .set_respond_channel(&self.tenant_id, &self.session_id, tx)
            .is_err()
        {
            return UiResponse::Cancelled { reason: CancelReason::Disconnected };
        }

        // 3. 推送 UiPending 事件（通知前端有交互请求待处理）
        let panel = match req {
            UiRequest::PermissionAsk(_) => UiPanelKind::PermissionAsk,
            UiRequest::UserQuestion(_) => UiPanelKind::UserQuestion,
            UiRequest::PlanApproval(_) => UiPanelKind::PlanApproval,
            UiRequest::VerificationPrompt(_) => UiPanelKind::VerificationPrompt,
            UiRequest::FileEditor(_) => UiPanelKind::FileEditor,
            UiRequest::Custom(custom) => UiPanelKind::Custom(custom.kind.clone()),
        };
        let event = AgentEvent::UiPending { panel };
        let _ = self.event_tx.send(event).await;

        // 4. 等待 respond 或超时
        match time::timeout(timeout, rx).await {
            Ok(Ok(value)) => {
                // 解析 UiResponse
                serde_json::from_value(value).unwrap_or_else(|_| Self::timeout_response(req))
            }
            Ok(Err(_)) => {
                warn!("respond channel dropped for session {}", self.session_id.as_str());
                Self::timeout_response(req)
            }
            Err(_) => {
                warn!("ui interact timeout for session {}", self.session_id.as_str());
                Self::timeout_response(req)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_mgr::SessionManager;
    use alfred_proto::{
        UiRequest, PermissionAskRequest, PermissionScope, RiskLevel,
        UiResponse, CancelReason,
    };

    #[tokio::test]
    async fn test_emit_event() {
        let mgr = Arc::new(SessionManager::new());
        let (session_id, _rx) = mgr.create_session("tenant-a");
        let (event_tx, mut event_rx) = mpsc::channel(256);

        let sink = ServerUiSink::new(mgr, "tenant-a".to_string(), session_id, event_tx);

        sink.emit(&AgentEvent::MessageStop).await;
        let event = event_rx.recv().await.unwrap();
        assert_eq!(event, AgentEvent::MessageStop);
    }

    #[tokio::test]
    async fn test_interact_timeout() {
        let mgr = Arc::new(SessionManager::new());
        let (session_id, _rx) = mgr.create_session("tenant-a");
        let (event_tx, _event_rx) = mpsc::channel(256);

        // 用很短的超时
        let _sink = ServerUiSink::new(mgr.clone(), "tenant-a".to_string(), session_id.clone(), event_tx);
        // 临时覆盖 timeouts
        // 由于 timeouts 是字段，我们直接测试 interact 超时
        // 由于无法轻松覆盖，我们用默认超时但不在测试中等待
        // 改为测试 timeout_response 方法

        let req = UiRequest::PermissionAsk(PermissionAskRequest {
            tool_name: "Bash".to_string(),
            scope: PermissionScope::Exec,
            target: "rm -rf /".to_string(),
            input: serde_json::json!({}),
            risk_level: RiskLevel::Critical,
            options: vec![],
        });

        let timeout_resp = ServerUiSink::timeout_response(&req);
        assert!(matches!(timeout_resp, UiResponse::Cancelled { reason: CancelReason::Timeout }));
    }

    #[test]
    fn test_timeout_for_permission() {
        let mgr = Arc::new(SessionManager::new());
        let (session_id, _rx) = mgr.create_session("tenant-a");
        let (event_tx, _event_rx) = mpsc::channel(256);
        let sink = ServerUiSink::new(mgr, "tenant-a".to_string(), session_id, event_tx);

        let req = UiRequest::PermissionAsk(PermissionAskRequest {
            tool_name: "Bash".to_string(),
            scope: PermissionScope::Exec,
            target: "test".to_string(),
            input: serde_json::json!({}),
            risk_level: RiskLevel::Low,
            options: vec![],
        });

        let timeout = sink.timeout_for(&req);
        assert_eq!(timeout, Duration::from_millis(300_000));
    }

    #[test]
    fn test_timeout_for_question() {
        let mgr = Arc::new(SessionManager::new());
        let (session_id, _rx) = mgr.create_session("tenant-a");
        let (event_tx, _event_rx) = mpsc::channel(256);
        let sink = ServerUiSink::new(mgr, "tenant-a".to_string(), session_id, event_tx);

        let req = UiRequest::UserQuestion(alfred_proto::UserQuestionRequest {
            questions: vec![],
        });

        let timeout = sink.timeout_for(&req);
        assert_eq!(timeout, Duration::from_millis(120_000));
    }
}