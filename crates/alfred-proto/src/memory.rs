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
}

/// 召回范围
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecallScope {
    pub min_score: f32,
    pub decay_factor: f32,
    pub max_results: usize,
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