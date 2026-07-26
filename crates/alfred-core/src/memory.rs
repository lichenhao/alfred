//! MemoryEngine trait + ProjectMemory/DocSection
//!
//! 记忆引擎管理三通道记忆：项目记忆、自管记忆、图记忆。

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
    ) -> Result<Vec<MemoryId>, MemoryError> {
        // 默认实现：无蒸馏
        let _ = (messages, scope);
        Ok(vec![])
    }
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

/// Noop 实现（MVP / 精简部署用）
pub struct NoopMemoryEngine;

#[async_trait]
impl MemoryEngine for NoopMemoryEngine {
    async fn load_project_memory(&self, _cwd: &Path) -> Result<ProjectMemory, MemoryError> {
        Ok(ProjectMemory {
            sections: vec![],
            source_path: std::path::PathBuf::new(),
        })
    }

    async fn recall_auto(&self, _: &str, _: &RecallScope) -> Result<Vec<MemoryEntry>, MemoryError> {
        Ok(vec![])
    }

    async fn store_auto(&self, _: MemoryEntry) -> Result<MemoryId, MemoryError> {
        Ok(MemoryId::nil())
    }

    async fn kg_query(&self, _: &KgQuery) -> Result<KgResult, MemoryError> {
        Ok(KgResult {
            entities: vec![],
            total: 0,
        })
    }

    async fn kg_upsert(&self, _: MemoryEntity, _: Vec<MemoryRelation>) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn kg_scoped_recall(&self, _: &str, _: &RecallScope) -> Result<Vec<ScoredEntity>, MemoryError> {
        Ok(vec![])
    }

    async fn task_frontier(&self, _: &DagId) -> Result<Vec<TaskNode>, MemoryError> {
        Ok(vec![])
    }

    async fn task_update(&self, _: &TaskId, _: TaskStatus) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn task_commit_dag(&self, plan: &ProposedPlan) -> Result<CommittedPlan, MemoryError> {
        Ok(CommittedPlan {
            dag_id: DagId::new(),
            root_task_id: TaskId::new(),
            steps_committed: plan.steps.len(),
            incomplete: false,
        })
    }

    async fn export_docs(&self, _: &ExportScope) -> Result<Vec<DocSection>, MemoryError> {
        Ok(vec![])
    }

    async fn export_dag(&self, _: &DagId) -> Result<String, MemoryError> {
        Ok(String::new())
    }
}