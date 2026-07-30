//! MemoryEngine trait + ProjectMemory/DocSection
//!
//! 记忆引擎管理三通道记忆：项目记忆、自管记忆、图记忆。
//! alfred-core 仅定义 trait；具体实现（InMemoryMemoryEngine / SqliteMemoryEngine）在 alfred-memory crate。

use std::path::Path;

use async_trait::async_trait;

use alfred_proto::{
    CommittedPlan, DagId, ExportScope, KgQuery, KgResult, MemoryEntry, MemoryEntity,
    MemoryError, MemoryId, MemoryRelation, ProposedPlan, RecallScope, ScoredEntity, TaskId,
    TaskNode, TaskStatus,
};

/// 记忆引擎 trait
#[async_trait]
pub trait MemoryEngine: Send + Sync {
    // 通道 A：项目记忆
    async fn load_project_memory(&self, cwd: &Path) -> Result<ProjectMemory, MemoryError>;

    // 通道 B：自管记忆
    async fn recall_auto(&self, query: &str, scope: &RecallScope) -> Result<Vec<MemoryEntry>, MemoryError>;
    async fn store_auto(&self, entry: MemoryEntry) -> Result<MemoryId, MemoryError>;

    // 通道 C：图记忆
    async fn kg_query(&self, q: &KgQuery) -> Result<KgResult, MemoryError>;
    async fn kg_upsert(
        &self,
        entity: MemoryEntity,
        relations: Vec<MemoryRelation>,
    ) -> Result<(), MemoryError>;
    async fn kg_scoped_recall(
        &self,
        query: &str,
        scope: &RecallScope,
    ) -> Result<Vec<ScoredEntity>, MemoryError>;

    // 任务 DAG
    async fn task_frontier(&self, dag_id: &DagId) -> Result<Vec<TaskNode>, MemoryError>;
    async fn task_update(&self, task_id: &TaskId, status: TaskStatus) -> Result<(), MemoryError>;
    async fn task_commit_dag(&self, plan: &ProposedPlan) -> Result<CommittedPlan, MemoryError>;

    // 文档化反向输出
    async fn export_docs(&self, scope: &ExportScope) -> Result<Vec<DocSection>, MemoryError>;
    async fn export_dag(&self, dag_id: &DagId) -> Result<String, MemoryError>;

    // 记忆蒸馏：从 forked agent 对话历史中提取关键记忆
    // 提取关键决策、错误教训、产物引用，存入 KG
    async fn distill(
        &self,
        messages: &[alfred_proto::Message],
        scope: &RecallScope,
    ) -> Result<Vec<MemoryId>, MemoryError>;
}

/// 项目记忆（CLAUDE.md / .alfred/memory/ 等）
#[derive(Debug, Clone)]
pub struct ProjectMemory {
    pub sections: Vec<DocSection>,
    pub source_path: std::path::PathBuf,
}

/// 文档段落
#[derive(Debug, Clone)]
pub struct DocSection {
    pub heading: String,
    pub content: String,
    pub source: String,
}