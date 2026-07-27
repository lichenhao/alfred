//! Session / SessionStore / SessionHandle / Conversation
//!
//! Session 是 agent 状态的根容器。Conversation 管理消息历史和 compact 投影。

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use parking_lot::RwLock;

use alfred_proto::{
    AcceptanceSpec, DagId, Message, SessionConfig, SessionError, SessionId, SessionMeta,
    SessionMode, SessionModeSnapshot, SuspendInfo, Usage,
};

/// SessionStore trait — 会话持久化
#[async_trait]
pub trait SessionStore: Send + Sync {
    async fn load(&self, id: &SessionId) -> Result<Session, SessionError>;
    async fn save(&self, sess: &Session) -> Result<(), SessionError>;
    async fn list(&self, filter: &SessionFilter) -> Result<Vec<SessionMeta>, SessionError>;
    async fn delete(&self, id: &SessionId) -> Result<(), SessionError>;
}

/// 会话过滤器
#[derive(Debug, Clone, Default)]
pub struct SessionFilter {
    pub mode: Option<SessionModeSnapshot>,
    pub since: Option<DateTime<Utc>>,
    pub limit: Option<usize>,
}

/// Session — agent 状态根容器
pub struct Session {
    pub id: SessionId,
    pub conversation: Conversation,
    pub config: SessionConfig,
    pub usage: Usage,
    pub permission_rules: Vec<alfred_proto::PermissionRule>,
    pub active_tools: HashSet<String>,
    pub task_dag_id: Option<DagId>,
    pub goal_ref: Option<GoalSpec>,
    pub mode: SessionMode,
    pub injection: crate::injection::InjectionChannels,
    pub boundary: usize,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 目标规范
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GoalSpec {
    pub description: String,
    pub acceptance_criteria: Vec<String>,
}

/// Conversation — 消息历史 + compact 投影
pub struct Conversation {
    pub messages: Vec<Message>,
    pub boundary: usize,
    pub task_anchors: HashSet<usize>,
}

impl Conversation {
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            boundary: 0,
            task_anchors: HashSet::new(),
        }
    }

    /// 追加消息，返回 index
    pub fn append(&mut self, msg: Message) -> usize {
        let idx = self.messages.len();
        self.messages.push(msg);
        idx
    }

    /// 返回 boundary 之后的消息（活跃窗口）
    pub fn active_messages(&self) -> &[Message] {
        &self.messages[self.boundary..]
    }

    /// 标记不可压缩的消息 index
    pub fn mark_task_anchor(&mut self, idx: usize) {
        self.task_anchors.insert(idx);
    }

    /// 克隆字段（Conversation 非 Clone，用于跨 await）
    pub fn clone_fields(&self) -> Conversation {
        Conversation {
            messages: self.messages.clone(),
            boundary: self.boundary,
            task_anchors: self.task_anchors.clone(),
        }
    }
}

impl Default for Conversation {
    fn default() -> Self {
        Self::new()
    }
}

/// SessionHandle trait — 运行时 session 操作接口
#[async_trait]
pub trait SessionHandle: Send + Sync {
    fn id(&self) -> &SessionId;
    async fn append_message(&self, msg: Message) -> Result<usize, SessionError>;
    async fn active_messages(&self) -> Result<Vec<Message>, SessionError>;
    async fn estimate_tokens(&self) -> Result<u32, SessionError>;
    fn mode(&self) -> SessionMode;
    async fn set_mode(&self, mode: SessionMode);
    fn injection(&self) -> &crate::injection::InjectionChannels;
}

/// SerializableSession — Session 的可序列化中间类型
/// 去除 InjectionChannels（含 mpsc::Receiver + CancellationToken，不可序列化）
/// 用于 SessionStore 持久化
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SerializableSession {
    pub id: String,
    pub messages: Vec<Message>,
    pub boundary: usize,
    pub task_anchors: Vec<usize>,
    pub config: SessionConfig,
    pub usage: Usage,
    pub permission_rules: Vec<alfred_proto::PermissionRule>,
    pub active_tools: Vec<String>,
    pub task_dag_id: Option<String>,
    pub goal_ref: Option<GoalSpec>,
    pub mode: SessionModeSnapshot,
    /// 挂起信息（mode=Suspended 时填充）
    pub suspend_info: Option<SuspendInfo>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl SerializableSession {
    /// 从 Session 提取可序列化部分
    pub fn from_session(sess: &Session) -> Self {
        Self {
            id: sess.id.as_str().to_string(),
            messages: sess.conversation.messages.clone(),
            boundary: sess.conversation.boundary,
            task_anchors: sess.conversation.task_anchors.iter().copied().collect(),
            config: sess.config.clone(),
            usage: sess.usage.clone(),
            permission_rules: sess.permission_rules.clone(),
            active_tools: sess.active_tools.iter().cloned().collect(),
            task_dag_id: sess.task_dag_id.as_ref().map(|d| d.as_str().to_string()),
            goal_ref: sess.goal_ref.clone(),
            mode: match &sess.mode {
                SessionMode::Normal => SessionModeSnapshot::Normal,
                SessionMode::Plan { .. } => SessionModeSnapshot::Plan,
                SessionMode::Suspended(_) => SessionModeSnapshot::Suspended,
            },
            suspend_info: match &sess.mode {
                SessionMode::Suspended(info) => Some(info.clone()),
                _ => None,
            },
            created_at: sess.created_at,
            updated_at: sess.updated_at,
        }
    }

    /// 恢复为 Session（创建新的 InjectionChannels）
    pub fn to_session(&self) -> Session {
        let (_, steer_rx) = tokio::sync::mpsc::channel(16);
        let (_, follow_up_rx) = tokio::sync::mpsc::channel(16);
        let (_, next_turn_rx) = tokio::sync::mpsc::channel(16);

        Session {
            id: SessionId(self.id.clone()),
            conversation: Conversation {
                messages: self.messages.clone(),
                boundary: self.boundary,
                task_anchors: self.task_anchors.iter().copied().collect(),
            },
            config: self.config.clone(),
            usage: self.usage.clone(),
            permission_rules: self.permission_rules.clone(),
            active_tools: self.active_tools.iter().cloned().collect(),
            task_dag_id: self.task_dag_id.as_ref().map(|s| DagId(s.clone())),
            goal_ref: self.goal_ref.clone(),
            mode: match self.mode {
                SessionModeSnapshot::Normal => SessionMode::Normal,
                SessionModeSnapshot::Plan => SessionMode::Plan {
                    prev_mode: Box::new(SessionMode::Normal),
                },
                SessionModeSnapshot::Suspended => {
                    // 恢复 Suspended 模式，使用持久化的 SuspendInfo
                    // 若无 SuspendInfo，构造一个最小的占位
                    let info = self.suspend_info.clone().unwrap_or(SuspendInfo {
                        session_id: SessionId(self.id.clone()),
                        turn: 0,
                        pending_request: None,
                        partial_state: alfred_proto::PartialState {
                            yielded_count: 0,
                            buffered_text: None,
                        },
                        timestamp: chrono::Utc::now(),
                    });
                    SessionMode::Suspended(info)
                }
            },
            injection: crate::injection::InjectionChannels {
                steer: steer_rx,
                interrupt: tokio_util::sync::CancellationToken::new(),
                follow_up: follow_up_rx,
                next_turn: next_turn_rx,
                mode: crate::injection::QueueMode::All,
                steer_propagation: crate::injection::SteerPropagation::None,
            },
            boundary: self.boundary,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_session(mode: SessionMode) -> Session {
        let (_, steer_rx) = tokio::sync::mpsc::channel(16);
        let (_, follow_up_rx) = tokio::sync::mpsc::channel(16);
        let (_, next_turn_rx) = tokio::sync::mpsc::channel(16);
        Session {
            id: SessionId::new(),
            conversation: Conversation::new(),
            config: SessionConfig {
                model: None,
                fallback_model: None,
                thinking_level: None,
                max_iterations: 50,
                max_continuations: 5,
                cost_budget_usd: None,
                acceptance_spec: None,
            },
            usage: Usage::zero(),
            permission_rules: vec![],
            active_tools: std::collections::HashSet::new(),
            task_dag_id: None,
            goal_ref: None,
            mode,
            injection: crate::injection::InjectionChannels {
                steer: steer_rx,
                interrupt: tokio_util::sync::CancellationToken::new(),
                follow_up: follow_up_rx,
                next_turn: next_turn_rx,
                mode: crate::injection::QueueMode::All,
                steer_propagation: crate::injection::SteerPropagation::None,
            },
            boundary: 0,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn test_serializable_plan_mode_preserved() {
        let sess = make_test_session(SessionMode::Plan {
            prev_mode: Box::new(SessionMode::Normal),
        });
        let serialized = SerializableSession::from_session(&sess);
        assert_eq!(serialized.mode, SessionModeSnapshot::Plan);

        let restored = serialized.to_session();
        assert!(
            matches!(restored.mode, SessionMode::Plan { .. }),
            "Plan mode should be preserved through serialization"
        );
    }

    #[test]
    fn test_serializable_suspended_mode_preserved() {
        let info = SuspendInfo {
            session_id: SessionId::new(),
            turn: 5,
            pending_request: None,
            partial_state: alfred_proto::PartialState {
                yielded_count: 3,
                buffered_text: Some("partial".to_string()),
            },
            timestamp: chrono::Utc::now(),
        };
        let sess = make_test_session(SessionMode::Suspended(info.clone()));
        let serialized = SerializableSession::from_session(&sess);
        assert_eq!(serialized.mode, SessionModeSnapshot::Suspended);
        assert_eq!(serialized.suspend_info, Some(info.clone()));

        let restored = serialized.to_session();
        match restored.mode {
            SessionMode::Suspended(restored_info) => {
                assert_eq!(restored_info.turn, 5);
                assert_eq!(restored_info.partial_state.yielded_count, 3);
            }
            _ => panic!("Suspended mode should be preserved through serialization"),
        }
    }

    #[test]
    fn test_serializable_normal_mode_preserved() {
        let sess = make_test_session(SessionMode::Normal);
        let serialized = SerializableSession::from_session(&sess);
        assert_eq!(serialized.mode, SessionModeSnapshot::Normal);
        let restored = serialized.to_session();
        assert!(matches!(restored.mode, SessionMode::Normal));
    }
}