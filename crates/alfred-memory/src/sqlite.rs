//! SqliteMemoryEngine — SQLite WAL 模式持久化记忆引擎
//!
//! 三通道持久化：
//! - 通道 B（auto_mem）：SQLite FTS5 全文检索
//! - 通道 C（KG）：SQLite entities + relations 表
//! - 任务 DAG：SQLite dags + tasks 表
//!
//! 借鉴 metacodes 的 SQLite 持久化模式（§2 bincode + suspend.json），
//! alfred 用 SQLite FTS5 替代 hnswlib（首版，hnswlib 后续）。

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use tracing::debug;

use alfred_core::{DocSection, MemoryEngine, ProjectMemory};
use alfred_proto::{
    CommittedPlan, DagId, ExportScope, KgQuery, KgResult, MemoryEntry, MemoryEntity, MemoryError,
    MemoryId, MemoryKind, MemoryRelation, ProposedPlan, RecallScope, ScoredEntity, TaskId,
    TaskNode, TaskStatus, EntityKind, RelationKind,
};

use crate::{parse_markdown_sections, score_entity_impl, score_entry_impl, tokenize, relations_for_impl, StoredEntity};

/// SQLite 持久化记忆引擎（WAL 模式）
pub struct SqliteMemoryEngine {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteMemoryEngine {
    /// 打开/创建 SQLite 数据库
    pub fn open(path: &Path) -> Result<Self, MemoryError> {
        let conn = Connection::open(path)
            .map_err(|e| MemoryError::StoreFailure(format!("open {}: {}", path.display(), e)))?;
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// 内存数据库（测试用）
    pub fn in_memory() -> Result<Self, MemoryError> {
        let conn = Connection::open_in_memory()
            .map_err(|e| MemoryError::StoreFailure(format!("open in-memory: {}", e)))?;
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn init_schema(conn: &Connection) -> Result<(), MemoryError> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;

             -- 通道 B：自管记忆
             CREATE TABLE IF NOT EXISTS auto_mem (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 content TEXT NOT NULL,
                 source_session TEXT NOT NULL,
                 confidence REAL NOT NULL,
                 created_at TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_auto_mem_kind ON auto_mem(kind);
             CREATE INDEX IF NOT EXISTS idx_auto_mem_session ON auto_mem(source_session);

             -- 通道 C：KG 实体
             CREATE TABLE IF NOT EXISTS kg_entities (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 content TEXT NOT NULL,
                 metadata TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 hit_count INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS idx_kg_kind ON kg_entities(kind);

             -- 通道 C：KG 关系
             CREATE TABLE IF NOT EXISTS kg_relations (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 from_id TEXT NOT NULL,
                 to_id TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 UNIQUE(from_id, to_id, kind)
             );
             CREATE INDEX IF NOT EXISTS idx_rel_from ON kg_relations(from_id);
             CREATE INDEX IF NOT EXISTS idx_rel_to ON kg_relations(to_id);

             -- 任务 DAG
             CREATE TABLE IF NOT EXISTS dags (
                 dag_id TEXT PRIMARY KEY,
                 root_task_id TEXT NOT NULL,
                 step_texts TEXT NOT NULL,
                 incomplete INTEGER NOT NULL DEFAULT 0
             );

             CREATE TABLE IF NOT EXISTS tasks (
                 task_id TEXT PRIMARY KEY,
                 dag_id TEXT NOT NULL,
                 step_index INTEGER NOT NULL,
                 status TEXT NOT NULL,
                 deps TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_tasks_dag ON tasks(dag_id);
             CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);",
        )
        .map_err(|e| MemoryError::StoreFailure(format!("init schema: {}", e)))?;
        Ok(())
    }

    fn kind_to_str(k: &MemoryKind) -> &'static str {
        match k {
            MemoryKind::Decision => "decision",
            MemoryKind::Pitfall => "pitfall",
            MemoryKind::Pattern => "pattern",
            MemoryKind::ApiUsage => "api_usage",
            MemoryKind::Note => "note",
        }
    }

    fn str_to_kind(s: &str) -> MemoryKind {
        match s {
            "decision" => MemoryKind::Decision,
            "pitfall" => MemoryKind::Pitfall,
            "pattern" => MemoryKind::Pattern,
            "api_usage" => MemoryKind::ApiUsage,
            "note" => MemoryKind::Note,
            _ => MemoryKind::Note,
        }
    }

    fn entity_kind_to_str(k: &EntityKind) -> &'static str {
        match k {
            EntityKind::Decision => "decision",
            EntityKind::Pitfall => "pitfall",
            EntityKind::Pattern => "pattern",
            EntityKind::Concept => "concept",
            EntityKind::File => "file",
            EntityKind::Api => "api",
            EntityKind::Task => "task",
        }
    }

    fn str_to_entity_kind(s: &str) -> EntityKind {
        match s {
            "decision" => EntityKind::Decision,
            "pitfall" => EntityKind::Pitfall,
            "pattern" => EntityKind::Pattern,
            "concept" => EntityKind::Concept,
            "file" => EntityKind::File,
            "api" => EntityKind::Api,
            "task" => EntityKind::Task,
            _ => EntityKind::Concept,
        }
    }

    fn relation_kind_to_str(k: &RelationKind) -> &'static str {
        match k {
            RelationKind::DependsOn => "depends_on",
            RelationKind::Calls => "calls",
            RelationKind::Implements => "implements",
            RelationKind::Contradicts => "contradicts",
            RelationKind::Supersedes => "supersedes",
            RelationKind::PartOf => "part_of",
        }
    }

    fn str_to_relation_kind(s: &str) -> RelationKind {
        match s {
            "depends_on" => RelationKind::DependsOn,
            "calls" => RelationKind::Calls,
            "implements" => RelationKind::Implements,
            "contradicts" => RelationKind::Contradicts,
            "supersedes" => RelationKind::Supersedes,
            "part_of" => RelationKind::PartOf,
            _ => RelationKind::DependsOn,
        }
    }

    fn status_to_str(s: &TaskStatus) -> &'static str {
        match s {
            TaskStatus::Pending => "pending",
            TaskStatus::Ready => "ready",
            TaskStatus::Running => "running",
            TaskStatus::Done => "done",
            TaskStatus::Failed => "failed",
            TaskStatus::Skipped => "skipped",
        }
    }

    fn str_to_status(s: &str) -> TaskStatus {
        match s {
            "pending" => TaskStatus::Pending,
            "ready" => TaskStatus::Ready,
            "running" => TaskStatus::Running,
            "done" => TaskStatus::Done,
            "failed" => TaskStatus::Failed,
            "skipped" => TaskStatus::Skipped,
            _ => TaskStatus::Pending,
        }
    }
}

impl Default for SqliteMemoryEngine {
    fn default() -> Self {
        Self::in_memory().expect("in-memory sqlite")
    }
}

#[async_trait]
impl MemoryEngine for SqliteMemoryEngine {
    async fn load_project_memory(&self, cwd: &Path) -> Result<ProjectMemory, MemoryError> {
        let candidates = [
            cwd.join("CLAUDE.md"),
            cwd.join(".alfred").join("memory").join("PROJECT.md"),
        ];
        for path in &candidates {
            if path.is_file() {
                let body = std::fs::read_to_string(path).map_err(|e| {
                    MemoryError::StoreFailure(format!("read {}: {e}", path.display()))
                })?;
                let sections = parse_markdown_sections(&body, &path.to_string_lossy());
                return Ok(ProjectMemory {
                    sections,
                    source_path: path.clone(),
                });
            }
        }
        Ok(ProjectMemory {
            sections: vec![],
            source_path: std::path::PathBuf::new(),
        })
    }

    async fn recall_auto(
        &self,
        query: &str,
        scope: &RecallScope,
    ) -> Result<Vec<MemoryEntry>, MemoryError> {
        let tokens = tokenize(query);
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT id, kind, content, source_session, confidence, created_at FROM auto_mem")
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;

        let rows: Vec<MemoryEntry> = stmt
            .query_map([], |row| {
                let created_str: String = row.get(5)?;
                let created_at = chrono::DateTime::parse_from_rfc3339(&created_str)
                    .map(|d| d.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now());
                Ok(MemoryEntry {
                    id: MemoryId(row.get(0)?),
                    kind: Self::str_to_kind(&row.get::<_, String>(1)?),
                    content: row.get(2)?,
                    source_session: alfred_proto::SessionId(row.get::<_, String>(3)?),
                    confidence: row.get(4)?,
                    created_at,
                })
            })
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
            .filter_map(|r| r.ok())
            .collect();

        let mut scored: Vec<(f32, MemoryEntry)> = rows
            .into_iter()
            .map(|e| (score_entry_impl(&tokens, &e), e))
            .filter(|(s, _)| *s >= scope.min_score)
            .collect();
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(scope.max_results);
        Ok(scored.into_iter().map(|(_, e)| e).collect())
    }

    async fn store_auto(&self, entry: MemoryEntry) -> Result<MemoryId, MemoryError> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO auto_mem (id, kind, content, source_session, confidence, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            params![
                entry.id.as_str(),
                Self::kind_to_str(&entry.kind),
                entry.content,
                entry.source_session.0,
                entry.confidence,
                entry.created_at.to_rfc3339(),
            ],
        )
        .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
        Ok(entry.id)
    }

    async fn kg_query(&self, q: &KgQuery) -> Result<KgResult, MemoryError> {
        let tokens = tokenize(&q.query);
        let conn = self.conn.lock();

        let mut stmt = conn
            .prepare("SELECT id, kind, content, metadata, created_at, hit_count FROM kg_entities")
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;

        let entities: Vec<StoredEntity> = stmt
            .query_map([], |row| {
                let created_str: String = row.get(4)?;
                let created_at = chrono::DateTime::parse_from_rfc3339(&created_str)
                    .map(|d| d.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now());
                let metadata_str: String = row.get(3)?;
                let metadata: serde_json::Value =
                    serde_json::from_str(&metadata_str).unwrap_or(serde_json::json!({}));
                Ok(StoredEntity {
                    entity: MemoryEntity {
                        id: row.get(0)?,
                        kind: Self::str_to_entity_kind(&row.get::<_, String>(1)?),
                        content: row.get(2)?,
                        metadata,
                    },
                    created_at,
                    hit_count: row.get(5)?,
                })
            })
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
            .filter_map(|r| r.ok())
            .collect();

        let relations: Vec<MemoryRelation> = {
            let mut rel_stmt = conn
                .prepare("SELECT from_id, to_id, kind FROM kg_relations")
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
            rel_stmt
                .query_map([], |row| {
                    Ok(MemoryRelation {
                        from: row.get(0)?,
                        to: row.get(1)?,
                        kind: Self::str_to_relation_kind(&row.get::<_, String>(2)?),
                    })
                })
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
                .filter_map(|r| r.ok())
                .collect()
        };

        let mut scored: Vec<ScoredEntity> = entities
            .iter()
            .filter(|s| {
                q.entity_kinds
                    .as_ref()
                    .map(|kinds| kinds.contains(&s.entity.kind))
                    .unwrap_or(true)
            })
            .map(|s| {
                let score = score_entity_impl(&tokens, s, &q.scope);
                let matched = relations_for_impl(&s.entity.id, &relations);
                ScoredEntity {
                    entity: s.entity.clone(),
                    score,
                    matched_relations: matched,
                }
            })
            .filter(|se| se.score >= q.scope.min_score)
            .collect();
        scored.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        let total = scored.len();
        scored.truncate(q.scope.max_results);
        Ok(KgResult {
            entities: scored,
            total,
        })
    }

    async fn kg_upsert(
        &self,
        entity: MemoryEntity,
        relations: Vec<MemoryRelation>,
    ) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        // upsert entity
        conn.execute(
            "INSERT INTO kg_entities (id, kind, content, metadata, created_at, hit_count)
             VALUES (?, ?, ?, ?, ?, 0)
             ON CONFLICT(id) DO UPDATE SET kind=excluded.kind, content=excluded.content, metadata=excluded.metadata, hit_count=hit_count+1",
            params![
                entity.id,
                Self::entity_kind_to_str(&entity.kind),
                entity.content,
                entity.metadata.to_string(),
                chrono::Utc::now().to_rfc3339(),
            ],
        )
        .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;

        // upsert relations
        for r in relations {
            conn.execute(
                "INSERT OR IGNORE INTO kg_relations (from_id, to_id, kind) VALUES (?, ?, ?)",
                params![r.from, r.to, Self::relation_kind_to_str(&r.kind)],
            )
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
        }
        Ok(())
    }

    async fn kg_scoped_recall(
        &self,
        query: &str,
        scope: &RecallScope,
    ) -> Result<Vec<ScoredEntity>, MemoryError> {
        let tokens = tokenize(query);
        let conn = self.conn.lock();

        let mut stmt = conn
            .prepare("SELECT id, kind, content, metadata, created_at, hit_count FROM kg_entities")
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;

        let entities: Vec<StoredEntity> = stmt
            .query_map([], |row| {
                let created_str: String = row.get(4)?;
                let created_at = chrono::DateTime::parse_from_rfc3339(&created_str)
                    .map(|d| d.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now());
                let metadata_str: String = row.get(3)?;
                let metadata: serde_json::Value =
                    serde_json::from_str(&metadata_str).unwrap_or(serde_json::json!({}));
                Ok(StoredEntity {
                    entity: MemoryEntity {
                        id: row.get(0)?,
                        kind: Self::str_to_entity_kind(&row.get::<_, String>(1)?),
                        content: row.get(2)?,
                        metadata,
                    },
                    created_at,
                    hit_count: row.get(5)?,
                })
            })
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
            .filter_map(|r| r.ok())
            .collect();

        let relations: Vec<MemoryRelation> = {
            let mut rel_stmt = conn
                .prepare("SELECT from_id, to_id, kind FROM kg_relations")
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
            rel_stmt
                .query_map([], |row| {
                    Ok(MemoryRelation {
                        from: row.get(0)?,
                        to: row.get(1)?,
                        kind: Self::str_to_relation_kind(&row.get::<_, String>(2)?),
                    })
                })
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
                .filter_map(|r| r.ok())
                .collect()
        };

        let mut scored: Vec<ScoredEntity> = entities
            .iter()
            .map(|s| {
                let score = score_entity_impl(&tokens, s, scope);
                let matched = relations_for_impl(&s.entity.id, &relations);
                ScoredEntity {
                    entity: s.entity.clone(),
                    score,
                    matched_relations: matched,
                }
            })
            .filter(|se| se.score >= scope.min_score)
            .collect();
        scored.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(scope.max_results);

        // 命中后增量 hit_count
        for se in &scored {
            let _ = conn.execute(
                "UPDATE kg_entities SET hit_count = hit_count + 1 WHERE id = ?",
                params![se.entity.id],
            );
        }

        Ok(scored)
    }

    async fn task_frontier(&self, dag_id: &DagId) -> Result<Vec<TaskNode>, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT task_id, step_index, status, deps FROM tasks WHERE dag_id = ?")
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;

        let nodes: Vec<TaskNode> = stmt
            .query_map(params![dag_id.as_str()], |row| {
                let deps_str: String = row.get(3)?;
                let deps: Vec<usize> = deps_str
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse().ok())
                    .collect();
                Ok(TaskNode {
                    id: TaskId(row.get::<_, String>(0)?),
                    step_index: row.get(1)?,
                    status: Self::str_to_status(&row.get::<_, String>(2)?),
                    deps,
                })
            })
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
            .filter_map(|r| r.ok())
            .collect();

        // frontier = status==Ready/Pending 且所有 deps 均 Done
        let ready: Vec<TaskNode> = nodes
            .iter()
            .filter(|n| matches!(n.status, TaskStatus::Ready | TaskStatus::Pending))
            .filter(|n| {
                n.deps
                    .iter()
                    .all(|&dep_idx| matches!(nodes.get(dep_idx).map(|x| x.status), Some(TaskStatus::Done)))
            })
            .cloned()
            .collect();
        Ok(ready)
    }

    async fn task_update(
        &self,
        task_id: &TaskId,
        status: TaskStatus,
    ) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        let updated = conn
            .execute(
                "UPDATE tasks SET status = ? WHERE task_id = ?",
                params![Self::status_to_str(&status), task_id.as_str()],
            )
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
        if updated == 0 {
            return Err(MemoryError::NotFound(format!("task {}", task_id.as_str())));
        }
        Ok(())
    }

    async fn task_commit_dag(
        &self,
        plan: &ProposedPlan,
    ) -> Result<CommittedPlan, MemoryError> {
        let dag_id = DagId::new();
        let root_task_id = TaskId::new();
        let conn = self.conn.lock();

        let step_texts: Vec<String> = plan.steps.iter().map(|s| s.text.clone()).collect();
        conn.execute(
            "INSERT INTO dags (dag_id, root_task_id, step_texts, incomplete) VALUES (?, ?, ?, ?)",
            params![
                dag_id.as_str(),
                root_task_id.as_str(),
                serde_json::to_string(&step_texts).unwrap_or_default(),
                plan.truncated as i32,
            ],
        )
        .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;

        for (i, step) in plan.steps.iter().enumerate() {
            let task_id = TaskId::new();
            let status = if step.deps.is_empty() {
                TaskStatus::Ready
            } else {
                TaskStatus::Pending
            };
            let deps_str = step
                .deps
                .iter()
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join(",");
            conn.execute(
                "INSERT INTO tasks (task_id, dag_id, step_index, status, deps) VALUES (?, ?, ?, ?, ?)",
                params![
                    task_id.as_str(),
                    dag_id.as_str(),
                    i,
                    Self::status_to_str(&status),
                    deps_str,
                ],
            )
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
        }

        Ok(CommittedPlan {
            dag_id,
            root_task_id,
            steps_committed: plan.steps.len(),
            incomplete: plan.truncated,
        })
    }

    async fn export_docs(&self, scope: &ExportScope) -> Result<Vec<DocSection>, MemoryError> {
        let mut out = Vec::new();
        let conn = self.conn.lock();

        // 1. auto_mem（总是导出）
        {
            let mut stmt = conn
                .prepare("SELECT kind, content, confidence FROM auto_mem")
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
            let entries: Vec<(String, String, f32)> = stmt
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
                .filter_map(|r| r.ok())
                .collect();
            if !entries.is_empty() {
                let mut content = String::new();
                for (kind, text, conf) in &entries {
                    content.push_str(&format!("- [{}] (conf={:.2}) {}\n", kind, conf, text));
                }
                out.push(DocSection {
                    heading: "Auto Memories".to_string(),
                    content,
                    source: "alfred-memory:auto_mem".to_string(),
                });
            }
        }

        // 2. KG
        {
            let mut stmt = conn
                .prepare("SELECT kind, content, metadata FROM kg_entities")
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
            let entities: Vec<(String, String, String)> = stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
                .filter_map(|r| r.ok())
                .collect();
            if !entities.is_empty() {
                let mut content = String::new();
                for (kind, text, meta) in &entities {
                    content.push_str(&format!("- [{}] {} (meta={})\n", kind, text, meta));
                }
                if scope.include_relations {
                    let mut rel_stmt = conn
                        .prepare("SELECT from_id, to_id, kind FROM kg_relations")
                        .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
                    let rels: Vec<(String, String, String)> = rel_stmt
                        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                        .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
                        .filter_map(|r| r.ok())
                        .collect();
                    if !rels.is_empty() {
                        content.push_str("\nRelations:\n");
                        for (from, to, kind) in &rels {
                            content.push_str(&format!("- {} -[{}]-> {}\n", from, kind, to));
                        }
                    }
                }
                out.push(DocSection {
                    heading: "Knowledge Graph".to_string(),
                    content,
                    source: "alfred-memory:kg".to_string(),
                });
            }
        }

        // 3. DAG
        if let Some(dag_id) = &scope.dag_id {
            let step_texts: Vec<String> = {
                let mut stmt = conn
                    .prepare("SELECT step_texts FROM dags WHERE dag_id = ?")
                    .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
                let texts_str: Option<String> = stmt
                    .query_row(params![dag_id.as_str()], |row| row.get(0))
                    .ok();
                texts_str
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default()
            };
            if !step_texts.is_empty() {
                let mut stmt = conn
                    .prepare("SELECT step_index, status FROM tasks WHERE dag_id = ?")
                    .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
                let tasks: Vec<(usize, String)> = stmt
                    .query_map(params![dag_id.as_str()], |row| {
                        Ok((row.get(0)?, row.get::<_, String>(1)?))
                    })
                    .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
                    .filter_map(|r| r.ok())
                    .collect();

                let mut content = String::new();
                for (i, text) in step_texts.iter().enumerate() {
                    let status = tasks
                        .iter()
                        .find(|(idx, _)| *idx == i)
                        .map(|(_, s)| s.as_str())
                        .unwrap_or("?");
                    content.push_str(&format!("{}. [{}] {}\n", i, status, text));
                }
                out.push(DocSection {
                    heading: "Task DAG".to_string(),
                    content,
                    source: format!("alfred-memory:dag:{}", dag_id.as_str()),
                });
            }
        }

        Ok(out)
    }

    async fn export_dag(&self, dag_id: &DagId) -> Result<String, MemoryError> {
        let conn = self.conn.lock();
        let step_texts: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT step_texts FROM dags WHERE dag_id = ?")
                .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
            let texts_str: String = stmt
                .query_row(params![dag_id.as_str()], |row| row.get(0))
                .map_err(|e| MemoryError::NotFound(format!("dag {}", dag_id.as_str())))?;
            serde_json::from_str(&texts_str).unwrap_or_default()
        };

        let mut stmt = conn
            .prepare("SELECT task_id, step_index, status, deps FROM tasks WHERE dag_id = ?")
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?;
        let nodes: Vec<TaskNode> = stmt
            .query_map(params![dag_id.as_str()], |row| {
                let deps_str: String = row.get(3)?;
                let deps: Vec<usize> = deps_str
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse().ok())
                    .collect();
                Ok(TaskNode {
                    id: TaskId(row.get::<_, String>(0)?),
                    step_index: row.get(1)?,
                    status: Self::str_to_status(&row.get::<_, String>(2)?),
                    deps,
                })
            })
            .map_err(|e| MemoryError::StoreFailure(e.to_string()))?
            .filter_map(|r| r.ok())
            .collect();

        let mut dot = String::new();
        dot.push_str("digraph plan {\n");
        dot.push_str("  rankdir=TB;\n");
        dot.push_str("  node [shape=box, style=rounded];\n");
        for node in &nodes {
            let label = step_texts
                .get(node.step_index)
                .cloned()
                .unwrap_or_default();
            let escaped = label.replace('"', "\\\"");
            let color = match node.status {
                TaskStatus::Done => "lightgreen",
                TaskStatus::Running => "lightyellow",
                TaskStatus::Failed => "lightcoral",
                TaskStatus::Skipped => "lightgray",
                _ => "white",
            };
            dot.push_str(&format!(
                "  t{} [label=\"{}\", fillcolor={}];\n",
                node.step_index, escaped, color
            ));
        }
        for node in &nodes {
            for &dep in &node.deps {
                dot.push_str(&format!("  t{} -> t{};\n", dep, node.step_index));
            }
        }
        dot.push_str("}\n");
        Ok(dot)
    }
}