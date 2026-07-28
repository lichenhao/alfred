//! SessionManager — 多租户 session 管理
//!
//! 内存 session 注册表 + tenant 隔离

use std::sync::Arc;

use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use tokio::sync::mpsc;

use alfred_core::injection::SteerRequest;
use alfred_proto::{AgentEvent, SessionId};
use tokio_util::sync::CancellationToken;

/// session 的 SSE 事件广播通道 + 注入控制
pub struct SessionChannel {
    pub event_tx: mpsc::Sender<AgentEvent>,
    /// broadcast 事件通道（session_events SSE 订阅用，多消费者）
    pub event_broadcast: tokio::sync::broadcast::Sender<AgentEvent>,
    pub pending_respond: RwLock<Option<tokio::sync::oneshot::Sender<serde_json::Value>>>,
    /// steer 注入通道（inter-turn 追加需求）
    pub steer_tx: mpsc::Sender<SteerRequest>,
    /// interrupt 取消令牌（in-stream 中断）
    pub interrupt_cancel: CancellationToken,
    /// follow_up 注入通道（post-run 续跑）
    pub follow_up_tx: mpsc::Sender<String>,
    /// next_turn 注入通道
    pub next_turn_tx: mpsc::Sender<String>,
    /// receiver 端（build_injection 时 take，只能取一次）
    steer_rx: Mutex<Option<mpsc::Receiver<SteerRequest>>>,
    follow_up_rx: Mutex<Option<mpsc::Receiver<String>>>,
    next_turn_rx: Mutex<Option<mpsc::Receiver<String>>>,
}

impl SessionChannel {
    pub fn new() -> (Self, mpsc::Receiver<AgentEvent>) {
        let (event_tx, event_rx) = mpsc::channel(256);
        let (event_broadcast, _) = tokio::sync::broadcast::channel(256);
        let (steer_tx, steer_rx) = mpsc::channel::<SteerRequest>(16);
        let (follow_up_tx, follow_up_rx) = mpsc::channel::<String>(16);
        let (next_turn_tx, next_turn_rx) = mpsc::channel::<String>(16);
        (
            Self {
                event_tx,
                event_broadcast,
                pending_respond: RwLock::new(None),
                steer_tx,
                interrupt_cancel: CancellationToken::new(),
                follow_up_tx,
                next_turn_tx,
                steer_rx: Mutex::new(Some(steer_rx)),
                follow_up_rx: Mutex::new(Some(follow_up_rx)),
                next_turn_rx: Mutex::new(Some(next_turn_rx)),
            },
            event_rx,
        )
    }

    /// 构建 InjectionChannels（用于 AgentLoop）
    /// 消耗 SessionChannel 中存储的 receiver（只能调用一次）
    pub fn build_injection(&self) -> alfred_core::injection::InjectionChannels {
        let steer = self
            .steer_rx
            .lock()
            .take()
            .expect("build_injection called twice on same SessionChannel");
        let follow_up = self
            .follow_up_rx
            .lock()
            .take()
            .expect("build_injection called twice on same SessionChannel");
        let next_turn = self
            .next_turn_rx
            .lock()
            .take()
            .expect("build_injection called twice on same SessionChannel");
        alfred_core::injection::InjectionChannels {
            steer,
            interrupt: self.interrupt_cancel.clone(),
            follow_up,
            next_turn,
            mode: alfred_core::injection::QueueMode::All,
            steer_propagation: alfred_core::injection::SteerPropagation::None,
        }
    }
}

/// Session 管理器（多租户隔离）
pub struct SessionManager {
    /// tenant_id → session_id → SessionChannel
    sessions: DashMap<String, DashMap<SessionId, Arc<SessionChannel>>>,
}

impl SessionManager {
    pub fn new() -> Self {
        Self {
            sessions: DashMap::new(),
        }
    }

    /// 创建 session
    pub fn create_session(&self, tenant_id: &str) -> (SessionId, mpsc::Receiver<AgentEvent>) {
        let session_id = SessionId::new();
        let (channel, event_rx) = SessionChannel::new();

        let tenant_sessions = self.sessions
            .entry(tenant_id.to_string())
            .or_insert_with(DashMap::new);
        tenant_sessions.insert(session_id.clone(), Arc::new(channel));

        (session_id, event_rx)
    }

    /// 获取 session channel（验证 tenant 隔离）
    pub fn get_session(&self, tenant_id: &str, session_id: &SessionId) -> Option<Arc<SessionChannel>> {
        self.sessions.get(tenant_id)
            .and_then(|m| m.get(session_id).map(|v| v.clone()))
    }

    /// 删除 session
    pub fn delete_session(&self, tenant_id: &str, session_id: &SessionId) -> bool {
        if let Some(tenant_sessions) = self.sessions.get(tenant_id) {
            tenant_sessions.remove(session_id).is_some()
        } else {
            false
        }
    }

    /// 列出 tenant 的 session
    pub fn list_sessions(&self, tenant_id: &str) -> Vec<SessionId> {
        self.sessions.get(tenant_id)
            .map(|m| m.iter().map(|e| e.key().clone()).collect())
            .unwrap_or_default()
    }

    /// 验证 tenant 隔离（tenant A 不可见 tenant B session）
    pub fn is_isolated(&self, tenant_a: &str, tenant_b: &str) -> bool {
        if tenant_a == tenant_b {
            return true;
        }
        // 验证 A 的 session 不在 B 中
        if let Some(sessions_a) = self.sessions.get(tenant_a) {
            if let Some(sessions_b) = self.sessions.get(tenant_b) {
                for entry in sessions_a.iter() {
                    if sessions_b.contains_key(entry.key()) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// 设置 respond channel（用于 POST /respond）
    pub fn set_respond_channel(
        &self,
        tenant_id: &str,
        session_id: &SessionId,
        sender: tokio::sync::oneshot::Sender<serde_json::Value>,
    ) -> Result<(), ServerError> {
        let channel = self.get_session(tenant_id, session_id)
            .ok_or(ServerError::SessionNotFound)?;
        *channel.pending_respond.write() = Some(sender);
        Ok(())
    }
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

/// server 错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum ServerError {
    #[error("session not found")]
    SessionNotFound,
    #[error("tenant not found")]
    TenantNotFound,
    #[error("respond channel not set")]
    RespondChannelNotSet,
    #[error("io error: {0}")]
    IoError(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_and_get_session() {
        let mgr = SessionManager::new();
        let (id, _rx) = mgr.create_session("tenant-a");

        assert!(mgr.get_session("tenant-a", &id).is_some());
        assert!(mgr.get_session("tenant-b", &id).is_none());
    }

    #[test]
    fn test_delete_session() {
        let mgr = SessionManager::new();
        let (id, _rx) = mgr.create_session("tenant-a");

        assert!(mgr.delete_session("tenant-a", &id));
        assert!(mgr.get_session("tenant-a", &id).is_none());
    }

    #[test]
    fn test_delete_nonexistent() {
        let mgr = SessionManager::new();
        let id = SessionId::new();
        assert!(!mgr.delete_session("tenant-a", &id));
    }

    #[test]
    fn test_list_sessions() {
        let mgr = SessionManager::new();
        let (id1, _) = mgr.create_session("tenant-a");
        let (id2, _) = mgr.create_session("tenant-a");
        let (id3, _) = mgr.create_session("tenant-b");

        let list_a = mgr.list_sessions("tenant-a");
        assert_eq!(list_a.len(), 2);
        assert!(list_a.contains(&id1));
        assert!(list_a.contains(&id2));

        let list_b = mgr.list_sessions("tenant-b");
        assert_eq!(list_b.len(), 1);
        assert!(list_b.contains(&id3));
    }

    #[test]
    fn test_tenant_isolation() {
        let mgr = SessionManager::new();
        let (id1, _) = mgr.create_session("tenant-a");
        let (id2, _) = mgr.create_session("tenant-b");

        // tenant A 不可见 tenant B 的 session
        assert!(mgr.get_session("tenant-a", &id2).is_none());
        assert!(mgr.get_session("tenant-b", &id1).is_none());

        // 隔离验证
        assert!(mgr.is_isolated("tenant-a", "tenant-b"));
        assert!(mgr.is_isolated("tenant-a", "tenant-a"));
    }

    #[test]
    fn test_set_respond_channel() {
        let mgr = SessionManager::new();
        let (id, _rx) = mgr.create_session("tenant-a");

        let (tx, _rx2) = tokio::sync::oneshot::channel();
        assert!(mgr.set_respond_channel("tenant-a", &id, tx).is_ok());

        // 错误 tenant
        let (tx2, _rx3) = tokio::sync::oneshot::channel();
        assert!(mgr.set_respond_channel("tenant-b", &id, tx2).is_err());
    }
}