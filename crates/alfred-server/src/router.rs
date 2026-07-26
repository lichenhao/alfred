//! HTTP 路由 — axum router 定义
//!
//! REST API + SSE 流式响应

use std::pin::Pin;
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
use crate::engine::EngineHandle;

/// server 共享状态
#[derive(Clone)]
pub struct AppState {
    pub session_mgr: Arc<SessionManager>,
    pub engine: Arc<EngineHandle>,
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
        .route("/sessions/{id}/followup", post(followup))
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
            let err_stream: Pin<Box<dyn tokio_stream::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> = Box::pin(
                tokio_stream::iter(vec![
                    Ok::<_, std::convert::Infallible>(sse_event("error", &serde_json::json!({"error": "session not found"})))
                ])
            );
            return Sse::new(err_stream);
        }
    };

    // 构建 AgentLoop 事件流
    let agent_stream = state.engine.start_run(
        session_id.clone(),
        channel.clone(),
        req.message.clone(),
    );

    // 将 AgentStream 转为 SSE
    let stream: Pin<Box<dyn tokio_stream::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> = Box::pin(
        agent_stream.map(|result| {
            match result {
                Ok(event) => Ok::<_, std::convert::Infallible>(
                    sse_event("event", &serde_json::to_value(&event).unwrap_or_default())
                ),
                Err(_e) => Ok(sse_event("error", &serde_json::json!({"error": "agent loop error"}))),
            }
        })
    );

    Sse::new(stream)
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
        // 注入 steer 文本到 InjectionChannels
        let accepted = channel.steer_tx.try_send(req.text.clone()).is_ok();
        if accepted {
            let _ = channel.event_tx.send(AgentEvent::SteerInjected {
                text: req.text.clone(),
            }).await;
        }
        Json(SteerResult { accepted })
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
    if let Some(channel) = state.session_mgr.get_session("default", &session_id) {
        // 触发 CancellationToken 中断
        channel.interrupt_cancel.cancel();
        let _ = channel.event_tx.send(AgentEvent::InterruptProcessed {
            text: "interrupted".to_string(),
        }).await;
        Json(InterruptResult { interrupted: true })
    } else {
        Json(InterruptResult { interrupted: false })
    }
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
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Json<ContinueResult> {
    let session_id = SessionId(id);
    // 查找 session channel，推送 ContinueResumed 事件
    // 实际恢复需要 SessionStore load + spawn AgentLoop
    if let Some(channel) = state.session_mgr.get_session("default", &session_id) {
        let _ = channel.event_tx.send(AgentEvent::ContinueResumed {
            interruption_point: "resumed".to_string(),
        }).await;
        Json(ContinueResult { resumed: true })
    } else {
        Json(ContinueResult { resumed: false })
    }
}

/// followup 请求（post-run 续跑）
#[derive(Debug, Deserialize)]
struct FollowUpRequest {
    tenant_id: String,
    text: String,
}

async fn followup(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<FollowUpRequest>,
) -> Json<FollowUpResult> {
    let session_id = SessionId(id);
    if let Some(channel) = state.session_mgr.get_session(&req.tenant_id, &session_id) {
        let accepted = channel.follow_up_tx.try_send(req.text.clone()).is_ok();
        if accepted {
            let _ = channel.event_tx.send(AgentEvent::FollowUpStarted {
                text: req.text.clone(),
            }).await;
        }
        Json(FollowUpResult { accepted })
    } else {
        Json(FollowUpResult { accepted: false })
    }
}

#[derive(Debug, Serialize)]
struct ContinueResult {
    resumed: bool,
}

#[derive(Debug, Serialize)]
struct FollowUpResult {
    accepted: bool,
}

/// 创建 goal
#[derive(Debug, Deserialize, Serialize)]
struct CreateGoalRequest {
    description: String,
}

async fn create_goal(
    State(state): State<AppState>,
    Json(req): Json<CreateGoalRequest>,
) -> Json<CreateGoalResponse> {
    let goal_id = uuid::Uuid::new_v4().to_string();

    // spawn goal execution in background
    // goal 推送事件到 session_mgr 的 default tenant
    // 实际实现用 GoalCommander，这里用 EngineHandle.start_run 简化
    let goal_id_clone = goal_id.clone();
    let _description = req.description.clone();
    let _state = state.clone();
    tokio::spawn(async move {
        // goal 执行异步进行，事件通过 goal_events SSE 获取
        // 简化：记录 goal_id，实际执行需要 GoalCommander + officers
        tracing::info!("goal {} created: {}", goal_id_clone, _description);
    });

    Json(CreateGoalResponse {
        goal_id,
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
            engine: Arc::new(EngineHandle::new_mock()),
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
            engine: Arc::new(EngineHandle::new_mock()),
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
            engine: Arc::new(EngineHandle::new_mock()),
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

    #[tokio::test]
    async fn test_multi_tenant_isolation() {
        // tenant A 创建 session，tenant B 不能访问
        let state = AppState {
            session_mgr: Arc::new(SessionManager::new()),
            engine: Arc::new(EngineHandle::new_mock()),
        };

        // tenant A 创建 session
        let (session_id_a, _rx_a) = state.session_mgr.create_session("tenant-a");

        // tenant A 可以访问
        assert!(state.session_mgr.get_session("tenant-a", &session_id_a).is_some());

        // tenant B 不能访问 tenant A 的 session
        assert!(state.session_mgr.get_session("tenant-b", &session_id_a).is_none());

        // tenant B 创建自己的 session
        let (session_id_b, _rx_b) = state.session_mgr.create_session("tenant-b");
        assert!(state.session_mgr.get_session("tenant-b", &session_id_b).is_some());
        assert!(state.session_mgr.get_session("tenant-a", &session_id_b).is_none());
    }

    #[tokio::test]
    async fn test_multi_tenant_delete_isolation() {
        // tenant B 不能删除 tenant A 的 session
        let state = AppState {
            session_mgr: Arc::new(SessionManager::new()),
            engine: Arc::new(EngineHandle::new_mock()),
        };

        let (session_id_a, _rx) = state.session_mgr.create_session("tenant-a");

        // tenant B 尝试删除 tenant A 的 session（应该失败）
        let deleted = state.session_mgr.delete_session("tenant-b", &session_id_a);
        assert!(!deleted);

        // tenant A 可以删除自己的 session
        let deleted = state.session_mgr.delete_session("tenant-a", &session_id_a);
        assert!(deleted);
    }

    #[tokio::test]
    async fn test_session_isolation_different_tenants() {
        // 相同 session_id 在不同 tenant 下是独立的
        let state = AppState {
            session_mgr: Arc::new(SessionManager::new()),
            engine: Arc::new(EngineHandle::new_mock()),
        };

        let (id1, _) = state.session_mgr.create_session("tenant-1");
        let (id2, _) = state.session_mgr.create_session("tenant-2");

        // 两个 session_id 不同
        assert_ne!(id1, id2);

        // 各自只能访问自己的
        assert!(state.session_mgr.get_session("tenant-1", &id1).is_some());
        assert!(state.session_mgr.get_session("tenant-2", &id2).is_some());
        assert!(state.session_mgr.get_session("tenant-1", &id2).is_none());
        assert!(state.session_mgr.get_session("tenant-2", &id1).is_none());
    }
}