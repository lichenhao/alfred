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