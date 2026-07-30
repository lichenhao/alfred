//! alfred-infra 集成测试

use alfred_infra::{NetClient, NetSchedulerConfig, NetPriority, NetRequest, HttpMethod, SqliteSessionStore};
use alfred_core::SessionStore;
use alfred_core::session::SessionFilter;
use alfred_proto::SessionId;

#[tokio::test]
async fn test_sqlite_session_store_in_memory() {
    let store = SqliteSessionStore::in_memory().unwrap();

    // list empty
    let filter = SessionFilter::default();
    let list = store.list(&filter).await.unwrap();
    assert!(list.is_empty(), "expected empty list");

    // delete non-existent (should not error)
    let id = SessionId::new();
    store.delete(&id).await.unwrap();
}

#[tokio::test]
async fn test_net_client_creation() {
    let config = NetSchedulerConfig::default();
    let client = NetClient::new(config);
    assert_eq!(client.scheduler().config().max_concurrent, 64);
}

#[tokio::test]
async fn test_net_client_fetch_local() {
    // 测试 HTTP/1.1 基本请求（用 httpbin 或本地）
    let client = NetClient::new(NetSchedulerConfig::default());

    let req = NetRequest {
        url: "https://httpbin.org/get".to_string(),
        method: HttpMethod::Get,
        headers: vec![],
        body: None,
        priority: NetPriority::Background,
        timeout: std::time::Duration::from_secs(10),
    };

    // 网络请求可能失败（CI 环境），只验证不 panic
    let _ = client.fetch(req).await;
}

#[test]
fn test_protocol_preference() {
    use alfred_infra::ProtocolPreference;
    let pref = ProtocolPreference::PreferH3;
    assert_eq!(pref, ProtocolPreference::PreferH3);
}

#[tokio::test]
async fn test_sqlite_session_save_load_roundtrip() {
    use alfred_core::session::{Session, Conversation};
    use alfred_core::injection::InjectionChannels;
    use alfred_proto::{Message, Role, ContentBlock, Usage, SessionMode, SessionConfig};
    use tokio_util::sync::CancellationToken;

    let store = SqliteSessionStore::in_memory().unwrap();

    // 构建一个 Session
    let id = SessionId::new();
    let (_, steer_rx) = tokio::sync::mpsc::channel(16);
    let (_, fu_rx) = tokio::sync::mpsc::channel(16);
    let (_, nt_rx) = tokio::sync::mpsc::channel(16);
    let sess = Session {
        id: id.clone(),
        conversation: Conversation {
            messages: vec![
                Message {
                    role: Role::User,
                    content: vec![ContentBlock::Text("hello".to_string())],
                    interrupted: false,
                    metadata: None,
                },
                Message {
                    role: Role::Assistant,
                    content: vec![ContentBlock::Text("world".to_string())],
                    interrupted: false,
                    metadata: None,
                },
            ],
            boundary: 0,
            task_anchors: std::collections::HashSet::new(),
        },
        config: SessionConfig {
            model: None, fallback_model: None, thinking_level: None,
            max_iterations: 10, max_continuations: 3, cost_budget_usd: None,
            acceptance_spec: None,
        },
        usage: Usage::zero(),
        permission_rules: vec![],
        active_tools: std::collections::HashSet::new(),
        task_dag_id: None,
        goal_ref: None,
        mode: SessionMode::Normal,
        injection: InjectionChannels {
            steer: steer_rx,
            interrupt: CancellationToken::new(),
            follow_up: fu_rx,
            next_turn: nt_rx,
            mode: alfred_core::QueueMode::All,
            steer_propagation: alfred_core::SteerPropagation::None,
        },
        boundary: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    };

    // save
    store.save(&sess).await.unwrap();

    // load
    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.id, sess.id);
    assert_eq!(loaded.conversation.messages.len(), 2);
    assert_eq!(loaded.conversation.boundary, sess.conversation.boundary);
    // 验证消息内容
    match &loaded.conversation.messages[0].content[0] {
        ContentBlock::Text(t) => assert_eq!(t, "hello"),
        _ => panic!("expected text content"),
    }
}

#[tokio::test]
async fn test_sqlite_session_load_not_found() {
    let store = SqliteSessionStore::in_memory().unwrap();
    let id = SessionId::new();
    let result = store.load(&id).await;
    assert!(result.is_err());
    match result {
        Err(alfred_proto::SessionError::NotFound(_)) => {}
        Err(e) => panic!("expected NotFound, got: {:?}", e),
        Ok(_) => panic!("expected error"),
    }
}

#[tokio::test]
async fn test_sqlite_session_delete() {
    use alfred_core::session::{Session, Conversation};
    use alfred_core::injection::InjectionChannels;
    use alfred_proto::{Usage, SessionMode, SessionConfig};
    use tokio_util::sync::CancellationToken;

    let store = SqliteSessionStore::in_memory().unwrap();
    let id = SessionId::new();
    let (_, steer_rx) = tokio::sync::mpsc::channel(16);
    let (_, fu_rx) = tokio::sync::mpsc::channel(16);
    let (_, nt_rx) = tokio::sync::mpsc::channel(16);
    let sess = Session {
        id: id.clone(),
        conversation: Conversation::new(),
        config: SessionConfig {
            model: None, fallback_model: None, thinking_level: None,
            max_iterations: 10, max_continuations: 3, cost_budget_usd: None,
            acceptance_spec: None,
        },
        usage: Usage::zero(),
        permission_rules: vec![],
        active_tools: std::collections::HashSet::new(),
        task_dag_id: None,
        goal_ref: None,
        mode: SessionMode::Normal,
        injection: InjectionChannels {
            steer: steer_rx, interrupt: CancellationToken::new(),
            follow_up: fu_rx, next_turn: nt_rx,
            mode: alfred_core::QueueMode::All,
            steer_propagation: alfred_core::SteerPropagation::None,
        },
        boundary: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    };

    store.save(&sess).await.unwrap();
    store.delete(&id).await.unwrap();
    // 再 load 应该 NotFound
    assert!(store.load(&id).await.is_err());
}