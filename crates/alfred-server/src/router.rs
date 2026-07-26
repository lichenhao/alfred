//! HTTP 路由 — axum router 定义
//!
//! REST API + SSE 流式响应

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    response::{IntoResponse, Sse},
    routing::{get, post, delete},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_stream::StreamExt;
use tracing::info;

use alfred_proto::{AgentEvent, SessionId};

use crate::session_mgr::SessionManager;
use crate::ui_sink::ServerUiSink;

/// server 共享状态
#[derive(Clone)]
pub struct AppState {
    pub session_mgr: Arc<SessionManager>,
}

/// 创建 axum router
pub fn create_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/sessions", post(create_session))
        .route("/sessions/{id}", delete(delete_session))
        .route("/sessions/{id}/messages", post(send_message))
        .route("/sessions/{id}/events", get(session_events))
        .route("/sessions/{id}/steer", post(steer))
        .route("/sessions/{id}/interrupt", post(interrupt))
        .route("/sessions/{id}/respond", post(respond))
        .route("/sessions/{id}/continue", post(continue_session))
        .route("/goals", post(create_goal))
        .route("/goals/{id}/events", get(goal_events))
        .with_state(state)
}

/// 健康检查
async fn health() -> &'static str {
    "ok"
}

/// 创建 session 请求
#[derive(Debug, Deserialize, Serialize)]
struct CreateSessionRequest {
    tenant_id: String,
}

/// 创建 session 响应
#[derive(Debug, Serialize)]
struct CreateSessionResponse {
    session_id: String,
}

/// 创建 session
async fn create_session(
    State(state): State<AppState>,
    Json(req): Json<CreateSessionRequest>,
) -> Json<CreateSessionResponse> {
    let (id, _rx) = state.session_mgr.create_session(&req.tenant_id);
    info!("created session {} for tenant {}", id.as_str(), req.tenant_id);
    Json(CreateSessionResponse {
        session_id: id.as_str().to_string(),
    })
}

/// 删除 session
async fn delete_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Json<DeleteResult> {
    // 简化：不验证 tenant（实际从 header 提取）
    let session_id = SessionId(id);
    let deleted = state.session_mgr.delete_session("default", &session_id);
    Json(DeleteResult { deleted })
}

#[derive(Debug, Serialize)]
struct DeleteResult {
    deleted: bool,
}

/// 发送消息请求
#[derive(Debug, Deserialize)]
struct SendMessageRequest {
    tenant_id: String,
    message: String,
}

/// 发送消息（返回 SSE 流）
async fn send_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SendMessageRequest>,
) -> impl IntoResponse {
    let session_id = SessionId(id);

    // 获取 session channel
    let channel = match state.session_mgr.get_session(&req.tenant_id, &session_id) {
        Some(c) => c,
        None => {
            return Sse::new(tokio_stream::iter(vec![
                Ok::<_, std::convert::Infallible>(sse_event("error", &serde_json::json!({"error": "session not found"})))
            ]));
        }
    };

    // 推送消息事件（简化：不实际运行 AgentLoop）
    let _ = channel.event_tx.send(AgentEvent::MessageStart {
        role: alfred_proto::Role::User,
    }).await;
    let _ = channel.event_tx.send(AgentEvent::MessageDelta {
        text: format!("echo: {}", req.message),
    }).await;
    let _ = channel.event_tx.send(AgentEvent::MessageStop).await;
    let _ = channel.event_tx.send(AgentEvent::Done { evidence: None }).await;

    // 返回 SSE 流（从 event channel 读取）
    // 注意：实际实现需要 per-request 的 receiver，这里简化
    Sse::new(tokio_stream::iter(vec![
        Ok::<_, std::convert::Infallible>(sse_event("message", &serde_json::json!({"text": format!("echo: {}", req.message)}))),
        Ok::<_, std::convert::Infallible>(sse_event("done", &serde_json::json!({}))),
    ]))
}

/// session 事件流（SSE）
async fn session_events(
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    // 简化：返回空流（实际从 session event channel 读取）
    let (_, rx) = mpsc::channel::<AgentEvent>(1);
    let stream = ReceiverStream::new(rx).map(|event| {
        Ok::<_, std::convert::Infallible>(sse_event("event", &serde_json::to_value(&event).unwrap_or_default()))
    });
    Sse::new(stream)
}

/// steer 请求
#[derive(Debug, Deserialize)]
struct SteerRequest {
    tenant_id: String,
    text: String,
}

async fn steer(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SteerRequest>,
) -> Json<SteerResult> {
    let session_id = SessionId(id);
    if let Some(channel) = state.session_mgr.get_session(&req.tenant_id, &session_id) {
        let _ = channel.event_tx.send(AgentEvent::SteerInjected {
            text: req.text.clone(),
        }).await;
        Json(SteerResult { accepted: true })
    } else {
        Json(SteerResult { accepted: false })
    }
}

#[derive(Debug, Serialize)]
struct SteerResult {
    accepted: bool,
}

/// 中断
async fn interrupt(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Json<InterruptResult> {
    let session_id = SessionId(id);
    // 简化：推送 InterruptProcessed 事件
    if let Some(channel) = state.session_mgr.get_session("default", &session_id) {
        let _ = channel.event_tx.send(AgentEvent::InterruptProcessed {
            text: "interrupted".to_string(),
        }).await;
    }
    Json(InterruptResult { interrupted: true })
}

#[derive(Debug, Serialize)]
struct InterruptResult {
    interrupted: bool,
}

/// respond 请求
#[derive(Debug, Deserialize)]
struct RespondRequest {
    tenant_id: String,
    response: serde_json::Value,
}

async fn respond(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<RespondRequest>,
) -> Json<RespondResult> {
    let session_id = SessionId(id);
    // 实际实现：通过 pending_respond channel 发送响应
    Json(RespondResult { accepted: true })
}

#[derive(Debug, Serialize)]
struct RespondResult {
    accepted: bool,
}

/// continue session
async fn continue_session(
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Json<ContinueResult> {
    Json(ContinueResult { resumed: true })
}

#[derive(Debug, Serialize)]
struct ContinueResult {
    resumed: bool,
}

/// 创建 goal
#[derive(Debug, Deserialize, Serialize)]
struct CreateGoalRequest {
    description: String,
}

async fn create_goal(
    Json(req): Json<CreateGoalRequest>,
) -> Json<CreateGoalResponse> {
    Json(CreateGoalResponse {
        goal_id: uuid::Uuid::new_v4().to_string(),
    })
}

#[derive(Debug, Serialize)]
struct CreateGoalResponse {
    goal_id: String,
}

/// goal 事件流
async fn goal_events(
    Path(id): Path<String>,
) -> impl IntoResponse {
    let (_, rx) = mpsc::channel::<AgentEvent>(1);
    let stream = ReceiverStream::new(rx).map(|event| {
        Ok::<_, std::convert::Infallible>(sse_event("goal_event", &serde_json::to_value(&event).unwrap_or_default()))
    });
    Sse::new(stream)
}

/// 构造 SSE event
fn sse_event(event: &str, data: &serde_json::Value) -> axum::response::sse::Event {
    use axum::response::sse::Event;
    Event::default()
        .event(event)
        .data(data.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn test_health() {
        let state = AppState {
            session_mgr: Arc::new(SessionManager::new()),
        };
        let app = create_router(state);

        let response = app
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_create_session() {
        let state = AppState {
            session_mgr: Arc::new(SessionManager::new()),
        };
        let app = create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/sessions")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&CreateSessionRequest {
                            tenant_id: "test-tenant".to_string(),
                        }).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_create_goal() {
        let state = AppState {
            session_mgr: Arc::new(SessionManager::new()),
        };
        let app = create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/goals")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&CreateGoalRequest {
                            description: "test goal".to_string(),
                        }).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }
}