//! Memory 相关纯数据类型

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::session::SessionId;

/// 记忆 ID（强类型 newtype）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct MemoryId(pub String);

impl MemoryId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    pub fn nil() -> Self {
        Self(String::new())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for MemoryId {
    fn default() -> Self {
        Self::new()
    }
}

/// 记忆类别
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum MemoryKind {
    Decision,
    Pattern,
    Pitfall,
    ApiUsage,
    Note,
}

/// 记忆条目
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryEntry {
    pub id: MemoryId,
    pub kind: MemoryKind,
    pub content: String,
    pub source_session: SessionId,
    pub confidence: f32,
    pub created_at: DateTime<Utc>,
    /// 记忆层级：Session / Project / ProjectGroup / User
    /// 默认 Session（向后兼容）。ProjectGroup 级别跨同一个人的多个项目共享
    #[serde(default = "MemoryLevel::default_str")]
    pub level: MemoryLevel,
}

/// 记忆层级——控制记忆的可见范围和共享程度
///
/// 层级从低到高：
/// - `Session` — 仅当前会话可见（临时记忆）
/// - `Project` — 当前项目内跨会话共享（`.alfred/memory/`）
/// - `ProjectGroup` — 跨同一人的多个关联项目共享（编码习惯、风格偏好）
/// - `User` — 用户级全局共享（`~/.alfred/memory/`）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLevel {
    Session,
    Project,
    ProjectGroup,
    User,
}

impl MemoryLevel {
    /// `#[serde(default)]` 需要的函数，返回 "session"
    fn default_str() -> Self {
        MemoryLevel::Session
    }
}

impl Default for MemoryLevel {
    fn default() -> Self {
        MemoryLevel::Session
    }
}

/// 召回范围
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecallScope {
    pub min_score: f32,
    pub decay_factor: f32,
    pub max_results: usize,
    /// 召回层级上限：只召回 <= 此层级的记忆
    /// None 表示不限（全部层级）
    #[serde(default)]
    pub max_level: Option<MemoryLevel>,
}

/// 实体类别（知识图谱）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Concept,
    Decision,
    File,
    Api,
    Pattern,
    Pitfall,
    Task,
}

/// 图记忆实体
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryEntity {
    pub id: String,
    pub kind: EntityKind,
    pub content: String,
    pub metadata: serde_json::Value,
}

/// 关系类别
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum RelationKind {
    DependsOn,
    Calls,
    Implements,
    Contradicts,
    Supersedes,
    PartOf,
}

/// 图记忆关系
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryRelation {
    pub from: String,
    pub to: String,
    pub kind: RelationKind,
}

/// 带分数的实体（召回结果）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScoredEntity {
    pub entity: MemoryEntity,
    pub score: f32,
    pub matched_relations: Vec<MemoryRelation>,
}

/// KG 查询
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KgQuery {
    pub query: String,
    pub scope: RecallScope,
    pub entity_kinds: Option<Vec<EntityKind>>,
}

/// KG 查询结果
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KgResult {
    pub entities: Vec<ScoredEntity>,
    pub total: usize,
}

/// 文档导出范围
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExportScope {
    pub session_id: Option<SessionId>,
    pub dag_id: Option<crate::task::DagId>,
    pub include_relations: bool,
}