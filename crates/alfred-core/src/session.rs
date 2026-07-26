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
#[derive(Debug, Clone)]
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