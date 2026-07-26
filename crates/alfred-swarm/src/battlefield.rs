//! SharedBattlefield — 军团间共享状态
//!
//! 共享消息板 + 产物仓库 + 任务 DAG + 资源锁 + 事件总线

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use dashmap::DashMap;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use alfred_proto::{Message, SessionId};

/// Agent ID
pub type AgentId = String;
/// 产物 ID
pub type ArtifactId = String;
/// 资源 ID
pub type ResourceId = String;

/// 军团间共享消息——Message 的扩展
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedMessage {
    pub inner: Message,
    pub from: AgentId,
    pub to: Option<AgentId>,
    pub visibility: MessageVisibility,
    pub timestamp: DateTime<Utc>,
}

/// 消息可见范围
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum MessageVisibility {
    All,
    OfficerOnly,
    CommanderOnly,
    DirectOnly,
}

/// 军团事件（用于 broadcast event bus）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SwarmEvent {
    AgentSpawned { agent_id: AgentId, role: String },
    AgentCompleted { agent_id: AgentId, success: bool },
    MessagePosted { from: AgentId, visibility: MessageVisibility },
    ArtifactStored { artifact_id: ArtifactId, by: AgentId },
    ResourceLocked { resource: ResourceId, by: AgentId },
    ResourceReleased { resource: ResourceId, by: AgentId },
    TaskAssigned { task_id: String, to: AgentId },
    TaskCompleted { task_id: String, by: AgentId, success: bool },
    GoalProgress { goal_id: String, completed: usize, total: usize },
}

/// 产物
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: ArtifactId,
    pub kind: String,
    pub content: Vec<u8>,
    pub created_by: AgentId,
    pub created_at: DateTime<Utc>,
}

/// SharedBattlefield — 共享战场
pub struct SharedBattlefield {
    pub messages: RwLock<Vec<SharedMessage>>,
    pub artifacts: RwLock<HashMap<ArtifactId, Artifact>>,
    pub resource_locks: DashMap<ResourceId, AgentId>,
    pub event_tx: broadcast::Sender<SwarmEvent>,
    pub session_id: SessionId,
}

impl SharedBattlefield {
    pub fn new(session_id: SessionId) -> Self {
        let (event_tx, _) = broadcast::channel(256);
        Self {
            messages: RwLock::new(Vec::new()),
            artifacts: RwLock::new(HashMap::new()),
            resource_locks: DashMap::new(),
            event_tx,
            session_id,
        }
    }

    /// 发布消息（from 由框架强制设置，agent 不可伪造）
    pub fn post_message(&self, msg: SharedMessage) {
        let from = msg.from.clone();
        let visibility = msg.visibility;
        self.messages.write().push(msg);
        let _ = self.event_tx.send(SwarmEvent::MessagePosted { from, visibility });
    }

    /// 获取对 agent 可见的消息
    pub fn visible_messages(&self, agent_id: &AgentId, role: &AgentRole) -> Vec<SharedMessage> {
        self.messages.read().iter()
            .filter(|m| match m.visibility {
                MessageVisibility::All => true,
                MessageVisibility::CommanderOnly => *role == AgentRole::Commander,
                MessageVisibility::OfficerOnly => {
                    *role == AgentRole::Commander || *role == AgentRole::Officer
                }
                MessageVisibility::DirectOnly => {
                    m.from == *agent_id || m.to.as_ref() == Some(agent_id)
                }
            })
            .cloned()
            .collect()
    }

    /// 存储产物
    pub fn store_artifact(&self, artifact: Artifact) {
        let id = artifact.id.clone();
        let by = artifact.created_by.clone();
        self.artifacts.write().insert(id.clone(), artifact);
        let _ = self.event_tx.send(SwarmEvent::ArtifactStored { artifact_id: id, by });
    }

    /// 获取产物
    pub fn get_artifact(&self, id: &ArtifactId) -> Option<Artifact> {
        self.artifacts.read().get(id).cloned()
    }

    /// 尝试锁定资源（返回是否成功）
    pub fn try_lock(&self, resource: &ResourceId, agent: &AgentId) -> bool {
        match self.resource_locks.entry(resource.clone()) {
            dashmap::mapref::entry::Entry::Occupied(_) => false,
            dashmap::mapref::entry::Entry::Vacant(e) => {
                e.insert(agent.clone());
                let _ = self.event_tx.send(SwarmEvent::ResourceLocked {
                    resource: resource.clone(),
                    by: agent.clone(),
                });
                true
            }
        }
    }

    /// 释放资源锁
    pub fn release_lock(&self, resource: &ResourceId, agent: &AgentId) -> bool {
        if let Some(entry) = self.resource_locks.get(resource) {
            if *entry.value() == *agent {
                drop(entry);
                self.resource_locks.remove(resource);
                let _ = self.event_tx.send(SwarmEvent::ResourceReleased {
                    resource: resource.clone(),
                    by: agent.clone(),
                });
                return true;
            }
        }
        false
    }

    /// 订阅事件流
    pub fn subscribe(&self) -> broadcast::Receiver<SwarmEvent> {
        self.event_tx.subscribe()
    }
}

/// Agent 角色
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentRole {
    Commander,
    Officer,
    Soldier,
}

#[cfg(test)]
mod tests {
    use super::*;
    use alfred_proto::{Message, ContentBlock};

    fn make_test_msg(from: &str, visibility: MessageVisibility) -> SharedMessage {
        SharedMessage {
            inner: Message {
                role: alfred_proto::Role::Assistant,
                content: vec![ContentBlock::Text("test".to_string())],
                interrupted: false,
                metadata: None,
            },
            from: from.to_string(),
            to: None,
            visibility,
            timestamp: Utc::now(),
        }
    }

    #[test]
    fn test_post_and_read_messages() {
        let bf = SharedBattlefield::new(SessionId::new());
        bf.post_message(make_test_msg("agent-1", MessageVisibility::All));
        bf.post_message(make_test_msg("agent-2", MessageVisibility::All));

        let visible = bf.visible_messages(&"agent-3".to_string(), &AgentRole::Soldier);
        assert_eq!(visible.len(), 2);
    }

    #[test]
    fn test_commander_only_visibility() {
        let bf = SharedBattlefield::new(SessionId::new());
        bf.post_message(make_test_msg("cmd", MessageVisibility::CommanderOnly));

        // soldier 不可见
        let visible = bf.visible_messages(&"soldier-1".to_string(), &AgentRole::Soldier);
        assert_eq!(visible.len(), 0);

        // commander 可见
        let visible = bf.visible_messages(&"cmd".to_string(), &AgentRole::Commander);
        assert_eq!(visible.len(), 1);
    }

    #[test]
    fn test_officer_only_visibility() {
        let bf = SharedBattlefield::new(SessionId::new());
        bf.post_message(make_test_msg("officer", MessageVisibility::OfficerOnly));

        // soldier 不可见
        let visible = bf.visible_messages(&"soldier".to_string(), &AgentRole::Soldier);
        assert_eq!(visible.len(), 0);

        // officer 可见
        let visible = bf.visible_messages(&"officer".to_string(), &AgentRole::Officer);
        assert_eq!(visible.len(), 1);

        // commander 也可见
        let visible = bf.visible_messages(&"cmd".to_string(), &AgentRole::Commander);
        assert_eq!(visible.len(), 1);
    }

    #[test]
    fn test_direct_only_visibility() {
        let bf = SharedBattlefield::new(SessionId::new());
        let mut msg = make_test_msg("agent-1", MessageVisibility::DirectOnly);
        msg.to = Some("agent-2".to_string());
        bf.post_message(msg);

        // agent-2 可见
        let visible = bf.visible_messages(&"agent-2".to_string(), &AgentRole::Soldier);
        assert_eq!(visible.len(), 1);

        // agent-3 不可见
        let visible = bf.visible_messages(&"agent-3".to_string(), &AgentRole::Soldier);
        assert_eq!(visible.len(), 0);

        // 发送者自己可见
        let visible = bf.visible_messages(&"agent-1".to_string(), &AgentRole::Soldier);
        assert_eq!(visible.len(), 1);
    }

    #[test]
    fn test_artifact_store_and_get() {
        let bf = SharedBattlefield::new(SessionId::new());
        let artifact = Artifact {
            id: "art-1".to_string(),
            kind: "file".to_string(),
            content: b"hello".to_vec(),
            created_by: "agent-1".to_string(),
            created_at: Utc::now(),
        };
        bf.store_artifact(artifact);

        let got = bf.get_artifact(&"art-1".to_string()).unwrap();
        assert_eq!(got.content, b"hello");
    }

    #[test]
    fn test_resource_lock() {
        let bf = SharedBattlefield::new(SessionId::new());
        let resource = "file.txt".to_string();

        // agent-1 锁定
        assert!(bf.try_lock(&resource, &"agent-1".to_string()));
        // agent-2 无法锁定
        assert!(!bf.try_lock(&resource, &"agent-2".to_string()));
        // agent-1 释放
        assert!(bf.release_lock(&resource, &"agent-1".to_string()));
        // agent-2 现在可以锁定
        assert!(bf.try_lock(&resource, &"agent-2".to_string()));
    }

    #[test]
    fn test_release_lock_wrong_agent() {
        let bf = SharedBattlefield::new(SessionId::new());
        let resource = "file.txt".to_string();
        bf.try_lock(&resource, &"agent-1".to_string());
        // agent-2 不能释放 agent-1 的锁
        assert!(!bf.release_lock(&resource, &"agent-2".to_string()));
    }

    #[test]
    fn test_event_subscription() {
        let bf = SharedBattlefield::new(SessionId::new());
        let mut rx = bf.subscribe();

        bf.post_message(make_test_msg("agent-1", MessageVisibility::All));
        let event = rx.try_recv().unwrap();
        match event {
            SwarmEvent::MessagePosted { from, .. } => assert_eq!(from, "agent-1"),
            _ => panic!("expected MessagePosted event"),
        }
    }
}