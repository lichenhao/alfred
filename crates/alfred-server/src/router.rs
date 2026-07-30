//! HTTP 路由 — axum router 定义
//!
//! REST API + SSE 流式响应

use std::pin::Pin;
use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{IntoResponse, Sse},
    routing::{get, post, delete},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use futures::StreamExt;
use tracing::info;

use alfred_proto::{AgentEvent, SessionId};

use crate::session_mgr::SessionManager;
use crate::engine::EngineHandle;

/// server 共享状态
#[derive(Clone)]
pub struct AppState {
    pub session_mgr: Arc<SessionManager>,
    pub engine: Arc<EngineHandle>,
    /// goal_id → 事件广播通道（broadcast 支持多消费者 SSE 订阅）
    pub goal_channels: Arc<dashmap::DashMap<String, tokio::sync::broadcast::Sender<AgentEvent>>>,
}

impl AppState {
    /// 用 production engine 构建测试用 AppState（基于临时目录的 new_production）
    pub fn new_mock() -> Self {
        let workdir = std::env::temp_dir();
        Self {
            session_mgr: Arc::new(SessionManager::new()),
            engine: Arc::new(EngineHandle::new_production(workdir)),
            goal_channels: Arc::new(dashmap::DashMap::new()),
        }
    }
}

/// 从 header 提取 tenant_id，缺失时返回 "default"
fn extract_tenant(headers: &HeaderMap) -> String {
    headers
        .get("x-tenant-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string()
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
    headers: HeaderMap,
) -> Json<DeleteResult> {
    let tenant = extract_tenant(&headers);
    let session_id = SessionId(id);
    let deleted = state.session_mgr.delete_session(&tenant, &session_id);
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
        state.session_mgr.clone(),
        req.tenant_id.clone(),
        session_id.clone(),
        channel.clone(),
        req.message.clone(),
    );

    // 将 AgentStream 转为 SSE
    let stream: Pin<Box<dyn tokio_stream::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> = Box::pin(
        agent_stream.map(|result| {
            match result {
                Ok(envelope) => Ok::<_, std::convert::Infallible>(
                    sse_event(envelope.r#type.as_str(), &serde_json::to_value(&envelope).unwrap_or_default())
                ),
                Err(_e) => Ok(sse_event("error", &serde_json::json!({"error": "agent loop error"}))),
            }
        })
    );

    Sse::new(stream)
}

/// session 事件流（SSE）
async fn session_events(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let tenant = extract_tenant(&headers);
    let session_id = SessionId(id);
    // 从 SessionChannel 的 broadcast 订阅事件（tenant 隔离校验）
    let rx = state.session_mgr.get_session(&tenant, &session_id)
        .map(|ch| ch.event_broadcast.subscribe());

    let stream: Box<dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Unpin + Send> = match rx {
        Some(rx) => {
            Box::new(
                tokio_stream::wrappers::BroadcastStream::new(rx)
                    .filter_map(|result| async move {
                        match result {
                            Ok(event) => Some(Ok(sse_event(event.type_name(), &serde_json::to_value(&event).unwrap_or_default()))),
                            Err(_) => None,
                        }
                    })
                    .boxed() // pin the async stream
            )
        }
        None => {
            Box::new(tokio_stream::empty::<Result<axum::response::sse::Event, std::convert::Infallible>>())
        }
    };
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
        let steer_req = alfred_core::injection::SteerRequest {
            text: req.text.clone(),
            propagate_to_subagent: None,
        };
        let accepted = channel.steer_tx.try_send(steer_req).is_ok();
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
    headers: HeaderMap,
) -> Json<InterruptResult> {
    let tenant = extract_tenant(&headers);
    let session_id = SessionId(id);
    if let Some(channel) = state.session_mgr.get_session(&tenant, &session_id) {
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
    if let Some(channel) = state.session_mgr.get_session(&req.tenant_id, &session_id) {
        let sender = {
            let mut guard = channel.pending_respond.write();
            guard.take()
        };
        match sender {
            Some(tx) => {
                let accepted = tx.send(req.response).is_ok();
                Json(RespondResult { accepted })
            }
            None => {
                // 没有 pending respond——可能是超时或无活跃 interact
                Json(RespondResult { accepted: false })
            }
        }
    } else {
        Json(RespondResult { accepted: false })
    }
}

#[derive(Debug, Serialize)]
struct RespondResult {
    accepted: bool,
}

/// continue session
async fn continue_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Json<ContinueResult> {
    let tenant = extract_tenant(&headers);
    let session_id = SessionId(id);
    if let Some(channel) = state.session_mgr.get_session(&tenant, &session_id) {
        let _ = channel.event_tx.send(AgentEvent::ContinueResumed {
            interruption_point: "resumed".to_string(),
        }).await;

        // 实际 spawn AgentLoop 续跑（用空 user message，conversation 由 session 保持）
        let session_mgr = state.session_mgr.clone();
        let engine = state.engine.clone();
        let tenant_id = tenant.clone();
        let sid = session_id.clone();
        let channel_clone = channel.clone();

        tokio::spawn(async move {
            let stream = engine.start_run(
                session_mgr,
                tenant_id,
                sid,
                channel_clone,
                "continue".to_string(),
            );
            // 消费流（SSE 事件已通过 ServerUiSink 推送）
            futures::pin_mut!(stream);
            while let Some(result) = stream.next().await {
                match result {
                    Ok(env) => match env.payload {
                        AgentEvent::Done { .. } => break,
                        AgentEvent::Error { .. } => break,
                        _ => {}
                    },
                    Err(_) => break,
                }
            }
        });

        tracing::info!(session_id = session_id.as_str(), "continue spawned AgentLoop");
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

    // 创建 goal 事件广播通道（broadcast 支持多 SSE 消费者）
    let (goal_tx, _) = tokio::sync::broadcast::channel::<AgentEvent>(256);
    state.goal_channels.insert(goal_id.clone(), goal_tx.clone());

    // spawn goal 执行：通过 GoalCommander 分派
    let goal_id_clone = goal_id.clone();
    let description = req.description.clone();
    let _state = state.clone();
    let caps = _state.engine.caps_template.clone_for_spawn();
    let _provider = _state.engine.provider.clone();
    let _tools = _state.engine.tools.clone();
    let _router = _state.engine.router.clone();
    tokio::spawn(async move {
        tracing::info!(goal_id = %goal_id_clone, description = %description, "goal execution started");

        // 推送 TaskStart 事件
        let _ = goal_tx.send(AgentEvent::TaskStart {
            task_id: alfred_proto::TaskId(goal_id_clone.clone()),
        });

        // 构建最小 GoalCommander + BaseAgent officer
        use alfred_swarm::{GoalCommander, GoalSpec, SwarmStrategy};
        use alfred_swarm::agent::{BaseAgent, AgentRole};
        let session_id = alfred_proto::SessionId::new();
        let commander = GoalCommander::new(session_id, SwarmStrategy::Hierarchical);
        let officer = std::sync::Arc::new(BaseAgent::new("officer-1".to_string(), AgentRole::Officer));
        commander.register_officer(officer);

        let spec = GoalSpec {
            goal_id: goal_id_clone.clone(),
            description,
            delivery_standard: "completed".to_string(),
            criteria: vec![],
            constraints: alfred_swarm::commander::GoalConstraints::default(),
        };

        let cancel = tokio_util::sync::CancellationToken::new();
        match commander.execute(spec, &caps, cancel).await {
            Ok(result) => {
                let _ = goal_tx.send(AgentEvent::TaskDone {
                    task_id: alfred_proto::TaskId(goal_id_clone.clone()),
                });
                tracing::info!(goal_id = %goal_id_clone, success = result.success, "goal completed");
            }
            Err(e) => {
                let _ = goal_tx.send(AgentEvent::TaskFailed {
                    task_id: alfred_proto::TaskId(goal_id_clone.clone()),
                    error: format!("{:?}", e),
                });
                tracing::warn!(goal_id = %goal_id_clone, error = ?e, "goal failed");
            }
        }
        // 关闭通道
        drop(goal_tx);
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
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    // 从 goal_channels 获取 broadcast sender，订阅接收者用于 SSE 流
    let goal_tx = state.goal_channels.get(&id).map(|e| e.clone());

    let stream: Pin<Box<dyn tokio_stream::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> =
        if let Some(tx) = goal_tx {
            // goal 正在运行——订阅其事件
            let mut rx = tx.subscribe();
            Box::pin(async_stream::stream! {
                while let Ok(event) = rx.recv().await {
                    yield Ok::<_, std::convert::Infallible>(
                        sse_event("goal_event", &serde_json::to_value(&event).unwrap_or_default())
                    );
                }
            })
        } else {
            // goal 不存在——返回空流
            Box::pin(tokio_stream::empty())
        };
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
        let state = AppState::new_mock();
        let app = create_router(state);

        let response = app
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_create_session() {
        let state = AppState::new_mock();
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
        let state = AppState::new_mock();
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
        let state = AppState::new_mock();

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
        let state = AppState::new_mock();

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
        let state = AppState::new_mock();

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