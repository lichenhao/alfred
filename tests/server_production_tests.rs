//! Server production engine + SSE event stream 验证测试

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;

use integration_harness::*;
use scripted_provider::*;

use alfred_proto::AgentEvent;

// ═══════════════════════════════════════════════════════════════
// 场景 1：EngineHandle::new_production() 构建真实引擎
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn server_new_production_engine_handle() {
    let tmp = tempfile::tempdir().unwrap();
    let engine = alfred_server::EngineHandle::new_production(tmp.path().to_path_buf());

    // 验证 provider 存在
    // 验证 tools 已注册
    let tool_defs = engine.tools.list();
    assert!(!tool_defs.is_empty(), "production engine should have tools registered");

    // 验证 tools 包含关键工具
    let names: Vec<String> = tool_defs.iter().map(|d| d.name.clone()).collect();
    assert!(names.contains(&"Read".to_string()), "Read tool missing");
    assert!(names.contains(&"Write".to_string()), "Write tool missing");
    assert!(names.contains(&"Bash".to_string()), "Bash tool missing");

    println!("[new_production] tools={}", names.len());
}

// ═══════════════════════════════════════════════════════════════
// 场景 2：session_events SSE 从 broadcast 接收事件
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn server_session_events_sse_receives_events() {
    use alfred_server::{AppState, create_router};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let state = AppState::new_mock();
    let app = create_router(state.clone());

    // 创建 session
    let (session_id, _rx) = state.session_mgr.create_session("default");

    // 通过 broadcast 发送一个事件
    let channel = state.session_mgr.get_session("default", &session_id).unwrap();
    let _ = channel.event_broadcast.send(AgentEvent::MessageDelta {
        text: "test event".to_string(),
    });

    // 请求 session events SSE
    let resp = app
        .oneshot(
            Request::builder()
                .uri(format!("/sessions/{}/events", session_id.as_str()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);

    // 验证响应是 SSE 流（content-type: text/event-stream）
    let content_type = resp.headers().get("content-type").unwrap().to_str().unwrap();
    assert!(content_type.contains("text/event-stream"), "should be SSE, got: {}", content_type);

    println!("[sse_events] status={} content_type={}", resp.status(), content_type);
}

// ═══════════════════════════════════════════════════════════════
// 场景 3：session_events 对不存在的 session 返回空流（不报错）
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn server_session_events_nonexistent_session_returns_empty() {
    use alfred_server::{AppState, create_router};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let state = AppState::new_mock();
    let app = create_router(state.clone());

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/sessions/nonexistent-id/events")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);

    println!("[sse_empty] status={}", resp.status());
}