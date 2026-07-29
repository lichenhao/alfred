//! alfred-memory — 三通道记忆引擎（内存版，测试用）
//!
//! 内存 HashMap 实现，SQLite 持久化见 `sqlite` 模块。
//!
//! 三通道：
//! - 通道 A：项目记忆（load_project_memory 从 CLAUDE.md 加载）
//! - 通道 B：自管记忆（recall_auto / store_auto，HashMap）
//! - 通道 C：图记忆（kg_query / kg_upsert / kg_scoped_recall，HashMap）
//!
//! 另含任务 DAG（task_frontier / task_update / task_commit_dag）与文档导出
//!（export_docs / export_dag，GraphViz DOT）。

mod sqlite;
mod compactor;
mod kg_bridge;
mod consolidator;

pub use compactor::SimpleCompactor;
pub use kg_bridge::export_symbols_to_kg;
pub use consolidator::{consolidate, ConsolidatorConfig};

use std::collections::HashMap;
use std::path::Path;

use async_trait::async_trait;
use parking_lot::RwLock;
use tracing::debug;

use alfred_core::{DocSection, MemoryEngine, ProjectMemory};
use alfred_proto::{
    CommittedPlan, DagId, ExportScope, KgQuery, KgResult, MemoryEntry, MemoryEntity, MemoryError,
    MemoryId, MemoryKind, MemoryRelation, ProposedPlan, RecallScope, ScoredEntity, TaskId, TaskNode, TaskStatus,
    EntityKind,
};

pub use sqlite::SqliteMemoryEngine;

// ═══════════════════════════════════════════════════════════════
// 内部数据结构
// ═══════════════════════════════════════════════════════════════

/// 一个已提交的 DAG（任务图）
#[derive(Debug, Clone)]
struct StoredDag {
    nodes: Vec<TaskNode>,
    /// step_index -> PlanStep.text，用于 export
    step_texts: Vec<String>,
}

/// KG 内部实体记录（含被引用计数 / 时间戳用于 score 衰减）
#[derive(Debug, Clone)]
pub(crate) struct StoredEntity {
    pub entity: MemoryEntity,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub hit_count: u32,
}

// ═══════════════════════════════════════════════════════════════
// InMemoryMemoryEngine
// ═══════════════════════════════════════════════════════════════

/// 内存版记忆引擎（测试用，见 issues/P-02）。
///
/// 线程安全：内部所有字段使用 `parking_lot::RwLock` 保护。
pub struct InMemoryMemoryEngine {
    // 通道 B：自管记忆（id -> entry）
    auto_mem: RwLock<HashMap<MemoryId, MemoryEntry>>,
    // 通道 C：图记忆
    entities: RwLock<HashMap<String, StoredEntity>>,
    relations: RwLock<Vec<MemoryRelation>>,
    // 任务 DAG（dag_id -> dag）
    dags: RwLock<HashMap<DagId, StoredDag>>,
    // task_id -> (dag_id, step_index) 反查索引
    task_index: RwLock<HashMap<TaskId, (DagId, usize)>>,
}

impl Default for InMemoryMemoryEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryMemoryEngine {
    pub fn new() -> Self {
        Self {
            auto_mem: RwLock::new(HashMap::new()),
            entities: RwLock::new(HashMap::new()),
            relations: RwLock::new(Vec::new()),
            dags: RwLock::new(HashMap::new()),
            task_index: RwLock::new(HashMap::new()),
        }
    }
}

/// 简单关键词分词（小写、按非字母数字切分）
pub(crate) fn tokenize(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// MemoryLevel 数值化（用于 max_level 过滤）
pub(crate) fn memory_level_rank(level: alfred_proto::MemoryLevel) -> u8 {
    use alfred_proto::MemoryLevel;
    match level {
        MemoryLevel::Session => 0,
        MemoryLevel::Project => 1,
        MemoryLevel::ProjectGroup => 2,
        MemoryLevel::User => 3,
    }
}

/// 计算自管记忆条目的匹配分数（0.0..=1.0）
pub(crate) fn score_entry_impl(query_tokens: &[String], entry: &MemoryEntry) -> f32 {
    if query_tokens.is_empty() {
        return 1.0;
    }
    let content_lower = entry.content.to_lowercase();
    let mut hits = 0usize;
    for tok in query_tokens {
        if content_lower.contains(tok) {
            hits += 1;
        }
    }
    hits as f32 / query_tokens.len() as f32
}

/// 计算 KG 实体匹配分数 + 衰减
pub(crate) fn score_entity_impl(
    query_tokens: &[String],
    stored: &StoredEntity,
    scope: &RecallScope,
) -> f32 {
    if query_tokens.is_empty() {
        return 1.0;
    }
    let content_lower = stored.entity.content.to_lowercase();
    let mut hits = 0usize;
    for tok in query_tokens {
        if content_lower.contains(tok) {
            hits += 1;
        }
    }
    let raw = hits as f32 / query_tokens.len() as f32;
    if raw == 0.0 {
        return 0.0;
    }
    // 时间衰减：每命中一次 +hit_count 提升，时间越久越衰减
    let age_secs = chrono::Utc::now()
        .signed_duration_since(stored.created_at)
        .num_seconds()
        .max(0) as f32;
    let decay = scope.decay_factor.powf(age_secs / 3600.0); // 每小时衰减一次
    let boost = 1.0 + 0.05 * stored.hit_count as f32;
    (raw * decay * boost).clamp(0.0, 1.0)
}

/// 收集与某实体相关的所有关系
pub(crate) fn relations_for_impl(entity_id: &str, relations: &[MemoryRelation]) -> Vec<MemoryRelation> {
    relations
        .iter()
        .filter(|r| r.from == entity_id || r.to == entity_id)
        .cloned()
        .collect()
}

// ═══════════════════════════════════════════════════════════════
// MemoryEngine impl
// ═══════════════════════════════════════════════════════════════

#[async_trait]
impl MemoryEngine for InMemoryMemoryEngine {
    // ── 通道 A：项目记忆 ───────────────────────────────────────

    async fn load_project_memory(&self, cwd: &Path) -> Result<ProjectMemory, MemoryError> {
        // 层级加载：从 cwd 向上递归到 home/root，收集所有 CLAUDE.md，
        // 顺序为 root→cwd（子目录覆盖父目录），借鉴 metacodes §1.2 upward recursion
        let mut sections = Vec::new();
        let mut source_path = std::path::PathBuf::new();

        // 收集从 cwd 到 root 的所有 CLAUDE.md 路径（reverse: root first）
        let mut claude_paths = Vec::new();
        let mut current = Some(cwd);
        while let Some(dir) = current {
            let candidate = dir.join("CLAUDE.md");
            if candidate.is_file() {
                claude_paths.push(candidate);
            }
            // 也检查 .alfred/memory/PROJECT.md
            let project_md = dir.join(".alfred").join("memory").join("PROJECT.md");
            if project_md.is_file() {
                claude_paths.push(project_md);
            }
            current = dir.parent();
        }
        // 反转：root → cwd 顺序（父目录先加载，子目录覆盖）
        claude_paths.reverse();

        for path in &claude_paths {
            let body = std::fs::read_to_string(path).map_err(|e| {
                MemoryError::StoreFailure(format!("read {}: {e}", path.display()))
            })?;
            let parsed = parse_markdown_sections(&body, &path.to_string_lossy());
            debug!(
                "load_project_memory: loaded {} sections from {}",
                parsed.len(),
                path.display()
            );
            sections.extend(parsed);
            source_path = path.clone();
        }

        if sections.is_empty() {
            // 无文件：返回空，不视为错误
            return Ok(ProjectMemory {
                sections: vec![],
                source_path: std::path::PathBuf::new(),
            });
        }
        Ok(ProjectMemory {
            sections,
            source_path,
        })
    }

    // ── 通道 B：自管记忆 ───────────────────────────────────────

    async fn recall_auto(
        &self,
        query: &str,
        scope: &RecallScope,
    ) -> Result<Vec<MemoryEntry>, MemoryError> {
        let tokens = tokenize(query);
        let mem = self.auto_mem.read();
        let max_level_rank = scope.max_level.map(memory_level_rank);
        let mut scored: Vec<(f32, MemoryEntry)> = mem
            .values()
            .filter(|e| {
                // max_level 过滤：只召回 <= max_level 的记忆
                if let Some(max_rank) = max_level_rank {
                    memory_level_rank(e.level) <= max_rank
                } else {
                    true
                }
            })
            .map(|e| (score_entry_impl(&tokens, e), e.clone()))
            .filter(|(s, _)| *s >= scope.min_score)
            .collect();
        // 降序按分数
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(scope.max_results);
        Ok(scored.into_iter().map(|(_, e)| e).collect())
    }

    async fn store_auto(&self, entry: MemoryEntry) -> Result<MemoryId, MemoryError> {
        let id = entry.id.clone();
        let mut mem = self.auto_mem.write();
        mem.insert(id.clone(), entry);
        Ok(id)
    }

    // ── 通道 C：图记忆 ─────────────────────────────────────────

    async fn kg_query(&self, q: &KgQuery) -> Result<KgResult, MemoryError> {
        let tokens = tokenize(&q.query);
        let entities = self.entities.read();
        let relations = self.relations.read();
        let mut scored: Vec<ScoredEntity> = entities
            .values()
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
        let mut ents = self.entities.write();
        let existing = ents.contains_key(&entity.id);
        ents.insert(
            entity.id.clone(),
            StoredEntity {
                entity,
                created_at: chrono::Utc::now(),
                hit_count: if existing { 1 } else { 0 },
            },
        );
        drop(ents);
        if !relations.is_empty() {
            let mut rels = self.relations.write();
            // 去重 upsert：同 from/to/kind 视为已存在
            for r in relations {
                let dup = rels.iter().any(|existing| {
                    existing.from == r.from && existing.to == r.to && existing.kind == r.kind
                });
                if !dup {
                    rels.push(r);
                }
            }
        }
        Ok(())
    }

    async fn kg_scoped_recall(
        &self,
        query: &str,
        scope: &RecallScope,
    ) -> Result<Vec<ScoredEntity>, MemoryError> {
        let tokens = tokenize(query);
        let entities = self.entities.read();
        let relations = self.relations.read();
        let mut scored: Vec<ScoredEntity> = entities
            .values()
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
        // 命中后增量 hit_count（写锁）
        if !scored.is_empty() {
            drop(entities);
            drop(relations);
            let mut ents = self.entities.write();
            for se in &scored {
                if let Some(stored) = ents.get_mut(&se.entity.id) {
                    stored.hit_count = stored.hit_count.saturating_add(1);
                }
            }
        }
        Ok(scored)
    }

    // ── 任务 DAG ───────────────────────────────────────────────

    async fn task_frontier(&self, dag_id: &DagId) -> Result<Vec<TaskNode>, MemoryError> {
        let dags = self.dags.read();
        let dag = dags
            .get(dag_id)
            .ok_or_else(|| MemoryError::NotFound(format!("dag {}", dag_id.as_str())))?;
        // frontier = status==Ready 且所有 deps 均 Done
        let ready: Vec<TaskNode> = dag
            .nodes
            .iter()
            .filter(|n| matches!(n.status, TaskStatus::Ready | TaskStatus::Pending))
            .filter(|n| {
                n.deps
                    .iter()
                    .all(|&dep_idx| matches!(dag.nodes.get(dep_idx).map(|x| x.status), Some(TaskStatus::Done)))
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
        let idx = self.task_index.read();
        let (dag_id, step_idx) = idx
            .get(task_id)
            .cloned()
            .ok_or_else(|| MemoryError::NotFound(format!("task {}", task_id.as_str())))?;
        drop(idx);
        let mut dags = self.dags.write();
        let dag = dags
            .get_mut(&dag_id)
            .ok_or_else(|| MemoryError::NotFound(format!("dag {}", dag_id.as_str())))?;
        let node = dag
            .nodes
            .get_mut(step_idx)
            .ok_or_else(|| MemoryError::NotFound(format!("step {step_idx}")))?;
        node.status = status;
        Ok(())
    }

    async fn task_commit_dag(
        &self,
        plan: &ProposedPlan,
    ) -> Result<CommittedPlan, MemoryError> {
        let dag_id = DagId::new();
        let root_task_id = TaskId::new();
        let nodes: Vec<TaskNode> = plan
            .steps
            .iter()
            .enumerate()
            .map(|(i, step)| TaskNode {
                id: TaskId::new(),
                step_index: i,
                status: if step.deps.is_empty() {
                    TaskStatus::Ready
                } else {
                    TaskStatus::Pending
                },
                deps: step.deps.clone(),
            })
            .collect();
        let step_texts: Vec<String> = plan.steps.iter().map(|s| s.text.clone()).collect();
        // 反查索引
        {
            let mut idx = self.task_index.write();
            for node in &nodes {
                idx.insert(node.id.clone(), (dag_id.clone(), node.step_index));
            }
        }
        let steps_committed = nodes.len();
        let incomplete = plan.truncated;
        {
            let mut dags = self.dags.write();
            dags.insert(
                dag_id.clone(),
                StoredDag {
                    nodes,
                    step_texts,
                },
            );
        }
        Ok(CommittedPlan {
            dag_id,
            root_task_id,
            steps_committed,
            incomplete,
        })
    }

    // ── 文档导出 ───────────────────────────────────────────────

    async fn export_docs(&self, scope: &ExportScope) -> Result<Vec<DocSection>, MemoryError> {
        let mut out = Vec::new();
        // 1. 自管记忆（按 session 过滤）
        {
            let mem = self.auto_mem.read();
            let mut entries: Vec<&MemoryEntry> = mem
                .values()
                .filter(|e| {
                    scope
                        .session_id
                        .as_ref()
                        .map(|sid| *sid == e.source_session)
                        .unwrap_or(true)
                })
                .collect();
            entries.sort_by_key(|e| e.created_at);
            if !entries.is_empty() {
                let mut content = String::new();
                for e in &entries {
                    content.push_str(&format!(
                        "- [{:?}] (conf={:.2}) {}\n",
                        e.kind, e.confidence, e.content
                    ));
                }
                out.push(DocSection {
                    heading: "Auto Memories".to_string(),
                    content,
                    source: "alfred-memory:auto_mem".to_string(),
                });
            }
        }
        // 2. KG 实体 + 关系
        {
            let ents = self.entities.read();
            let rels = self.relations.read();
            if !ents.is_empty() {
                let mut content = String::new();
                for s in ents.values() {
                    content.push_str(&format!(
                        "- [{:?}] {} (meta={})\n",
                        s.entity.kind, s.entity.content, s.entity.metadata
                    ));
                }
                if scope.include_relations && !rels.is_empty() {
                    content.push_str("\nRelations:\n");
                    for r in rels.iter() {
                        content.push_str(&format!(
                            "- {} -[{:?}]-> {}\n",
                            r.from, r.kind, r.to
                        ));
                    }
                }
                out.push(DocSection {
                    heading: "Knowledge Graph".to_string(),
                    content,
                    source: "alfred-memory:kg".to_string(),
                });
            }
        }
        // 3. DAG（可选）
        if let Some(dag_id) = &scope.dag_id {
            let dags = self.dags.read();
            if let Some(dag) = dags.get(dag_id) {
                let mut content = String::new();
                for (i, text) in dag.step_texts.iter().enumerate() {
                    let status = dag
                        .nodes
                        .get(i)
                        .map(|n| format!("{:?}", n.status))
                        .unwrap_or_else(|| "?".into());
                    content.push_str(&format!("{i}. [{status}] {text}\n"));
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
        let dags = self.dags.read();
        let dag = dags
            .get(dag_id)
            .ok_or_else(|| MemoryError::NotFound(format!("dag {}", dag_id.as_str())))?;
        let mut dot = String::new();
        dot.push_str("digraph plan {\n");
        dot.push_str("  rankdir=TB;\n");
        dot.push_str("  node [shape=box, style=rounded];\n");
        // 节点
        for node in &dag.nodes {
            let label = dag
                .step_texts
                .get(node.step_index)
                .cloned()
                .unwrap_or_default();
            let escaped = label.replace('"', "\\\"");
            let color = match node.status {
                TaskStatus::Done => "lightgreen",
                TaskStatus::Running => "lightyellow",
                TaskStatus::Failed => "lightcoral",
                TaskStatus::Skipped => "lightgray",
                TaskStatus::Ready => "lightblue",
                TaskStatus::Pending => "white",
            };
            dot.push_str(&format!(
                "  t{} [label=\"{}: {}\", fillcolor={}];\n",
                node.step_index, node.step_index, escaped, color
            ));
        }
        // 依赖边
        for node in &dag.nodes {
            for &dep in &node.deps {
                dot.push_str(&format!("  t{} -> t{};\n", dep, node.step_index));
            }
        }
        dot.push_str("}\n");
        Ok(dot)
    }

    // ── 记忆蒸馏 ─────────────────────────────────────────────
    // 从 forked agent 对话历史中提取关键记忆
    async fn distill(
        &self,
        messages: &[alfred_proto::Message],
        scope: &RecallScope,
    ) -> Result<Vec<MemoryId>, MemoryError> {
        let mut extracted_ids = Vec::new();
        let session_id = alfred_proto::SessionId::new();

        for msg in messages {
            // 从 assistant 消息中提取关键决策和错误教训
            if matches!(msg.role, alfred_proto::Role::Assistant) {
                for block in &msg.content {
                    if let alfred_proto::ContentBlock::Text(text) = block {
                        // 启发式提取：
                        // 1. 包含 "决定"/"decision"/"choose" → Decision
                        // 2. 包含 "错误"/"error"/"fail"/"pitfall" → Pitfall
                        // 3. 包含 "模式"/"pattern"/"approach" → Pattern
                        let kind = if text.to_lowercase().contains("error")
                            || text.to_lowercase().contains("fail")
                            || text.to_lowercase().contains("错误")
                            || text.to_lowercase().contains("失败")
                        {
                            MemoryKind::Pitfall
                        } else if text.to_lowercase().contains("decision")
                            || text.to_lowercase().contains("decide")
                            || text.to_lowercase().contains("决定")
                            || text.to_lowercase().contains("选择")
                        {
                            MemoryKind::Decision
                        } else if text.to_lowercase().contains("pattern")
                            || text.to_lowercase().contains("approach")
                            || text.to_lowercase().contains("模式")
                        {
                            MemoryKind::Pattern
                        } else {
                            continue;
                        };

                        // 截取前 500 字符作为记忆内容（char-boundary 安全）
                        let content = if text.chars().count() > 500 {
                            text.chars().take(500).collect::<String>()
                        } else {
                            text.clone()
                        };

                        let id = MemoryId::new();
                        let entry = MemoryEntry {
                            id: id.clone(),
                            kind,
                            content,
                            source_session: session_id.clone(),
                            confidence: 0.7,
                            created_at: chrono::Utc::now(),
                            level: alfred_proto::MemoryLevel::Session,
                        };
                        self.store_auto(entry).await?;
                        extracted_ids.push(id);
                    }
                }
            }
        }

        // 同时 upsert 到 KG（作为 Decision/Pitfall 实体）
        for id in &extracted_ids {
            let entity = MemoryEntity {
                id: id.as_str().to_string(),
                kind: EntityKind::Decision,
                content: format!("distilled-{}", id.as_str()),
                metadata: serde_json::json!({}),
            };
            self.kg_upsert(entity, vec![]).await?;
        }

        let _ = scope;
        Ok(extracted_ids)
    }
}

// ═══════════════════════════════════════════════════════════════
// 辅助：Markdown 段落解析
// ═══════════════════════════════════════════════════════════════

/// 简单 Markdown 段落解析：每个 `#`/`##`/`###` 标题切一段。
/// 无标题的内容归入 "Overview"。
pub(crate) fn parse_markdown_sections(body: &str, source: &str) -> Vec<DocSection> {
    let mut sections = Vec::new();
    let mut current_heading: Option<String> = None;
    let mut current_body = String::new();

    let flush = |sections: &mut Vec<DocSection>, heading: &mut Option<String>, body: &mut String| {
        if !body.is_empty() {
            sections.push(DocSection {
                heading: heading.take().unwrap_or_else(|| "Overview".to_string()),
                content: std::mem::take(body),
                source: source.to_string(),
            });
        }
    };

    for line in body.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("# ") {
            flush(&mut sections, &mut current_heading, &mut current_body);
            current_heading = Some(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            flush(&mut sections, &mut current_heading, &mut current_body);
            current_heading = Some(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("### ") {
            flush(&mut sections, &mut current_heading, &mut current_body);
            current_heading = Some(rest.trim().to_string());
        } else {
            current_body.push_str(line);
            current_body.push('\n');
        }
    }
    flush(&mut sections, &mut current_heading, &mut current_body);
    sections
}

// ═══════════════════════════════════════════════════════════════
// 测试
// ═══════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use alfred_proto::{EntityKind, MemoryKind, PlanStep, RelationKind, SessionId, Role, ContentBlock, Message};
    use chrono::Utc;

    fn scope(min_score: f32, max_results: usize) -> RecallScope {
        RecallScope {
            min_score,
            decay_factor: 0.9,
            max_results,
            max_level: None,
        }
    }

    fn make_entry(content: &str, kind: MemoryKind) -> MemoryEntry {
        MemoryEntry {
            id: MemoryId::new(),
            kind,
            content: content.to_string(),
            source_session: SessionId::new(),
            confidence: 0.8,
            created_at: Utc::now(),
            level: alfred_proto::MemoryLevel::Session,
        }
    }

    fn make_entity(id: &str, content: &str, kind: EntityKind) -> MemoryEntity {
        MemoryEntity {
            id: id.to_string(),
            kind,
            content: content.to_string(),
            metadata: serde_json::Value::Null,
        }
    }

    #[tokio::test]
    async fn store_and_recall_auto() {
        let eng = InMemoryMemoryEngine::new();
        let e1 = make_entry("Use tokio for async runtime", MemoryKind::Pattern);
        let e2 = make_entry("Avoid unwrap in production code", MemoryKind::Pitfall);
        let id1 = eng.store_auto(e1.clone()).await.unwrap();
        let _id2 = eng.store_auto(e2).await.unwrap();
        assert_eq!(id1.as_str(), e1.id.as_str());

        let res = eng
            .recall_auto("tokio async", &scope(0.3, 10))
            .await
            .unwrap();
        assert!(!res.is_empty());
        assert_eq!(res[0].content, "Use tokio for async runtime");
    }

    #[tokio::test]
    async fn recall_auto_respects_max_results() {
        let eng = InMemoryMemoryEngine::new();
        for i in 0..5 {
            let e = make_entry(&format!("pattern {i} rust async"), MemoryKind::Pattern);
            eng.store_auto(e).await.unwrap();
        }
        let res = eng
            .recall_auto("rust async", &scope(0.0, 2))
            .await
            .unwrap();
        assert_eq!(res.len(), 2);
    }

    #[tokio::test]
    async fn kg_upsert_and_query() {
        let eng = InMemoryMemoryEngine::new();
        let e1 = make_entity("api:tokio", "Tokio async runtime", EntityKind::Api);
        let e2 = make_entity(
            "api:reqwest",
            "HTTP client built on tokio",
            EntityKind::Api,
        );
        eng.kg_upsert(
            e1.clone(),
            vec![MemoryRelation {
                from: "api:reqwest".to_string(),
                to: "api:tokio".to_string(),
                kind: RelationKind::DependsOn,
            }],
        )
        .await
        .unwrap();
        eng.kg_upsert(e2.clone(), vec![])
            .await
            .unwrap();

        let q = KgQuery {
            query: "tokio".to_string(),
            scope: scope(0.1, 10),
            entity_kinds: None,
        };
        let res = eng.kg_query(&q).await.unwrap();
        assert!(res.total >= 1);
        assert!(res.entities.iter().any(|se| se.entity.id == "api:tokio"));
        // reqwest 通过关系被召回，但只有内容匹配才计入分数
        let reqwest_match = res
            .entities
            .iter()
            .find(|se| se.entity.id == "api:reqwest")
            .expect("reqwest should match tokio keyword via content");
        assert!(!reqwest_match.matched_relations.is_empty());
    }

    #[tokio::test]
    async fn kg_upsert_dedups_relations() {
        let eng = InMemoryMemoryEngine::new();
        let e = make_entity("e1", "entity one", EntityKind::Concept);
        let r = MemoryRelation {
            from: "e1".to_string(),
            to: "e2".to_string(),
            kind: RelationKind::Calls,
        };
        eng.kg_upsert(e.clone(), vec![r.clone()])
            .await
            .unwrap();
        eng.kg_upsert(e, vec![r]).await.unwrap();
        let rels = eng.relations.read();
        assert_eq!(rels.iter().filter(|x| x.from == "e1").count(), 1);
    }

    #[tokio::test]
    async fn kg_scoped_recall_scores_and_filters() {
        let eng = InMemoryMemoryEngine::new();
        let e = make_entity("p1", "pattern tokio runtime", EntityKind::Pattern);
        eng.kg_upsert(e, vec![]).await.unwrap();
        let res = eng
            .kg_scoped_recall("tokio", &scope(0.5, 10))
            .await
            .unwrap();
        assert_eq!(res.len(), 1);
        assert!(res[0].score >= 0.5);

        let res_miss = eng
            .kg_scoped_recall("nonexistent", &scope(0.5, 10))
            .await
            .unwrap();
        assert!(res_miss.is_empty());
    }

    #[tokio::test]
    async fn task_dag_commit_and_frontier() {
        let eng = InMemoryMemoryEngine::new();
        let plan = ProposedPlan {
            title: "test".into(),
            steps: vec![
                PlanStep {
                    text: "step 0".into(),
                    deps: vec![],
                },
                PlanStep {
                    text: "step 1".into(),
                    deps: vec![0],
                },
                PlanStep {
                    text: "step 2".into(),
                    deps: vec![1],
                },
            ],
            truncated: false,
        };
        let committed = eng.task_commit_dag(&plan).await.unwrap();
        assert_eq!(committed.steps_committed, 3);
        assert!(!committed.incomplete);

        // frontier：只有 step 0 是 Ready
        let frontier = eng
            .task_frontier(&committed.dag_id)
            .await
            .unwrap();
        assert_eq!(frontier.len(), 1);
        assert_eq!(frontier[0].step_index, 0);

        // 完成 step 0 后，step 1 进入 frontier
        eng.task_update(&frontier[0].id, TaskStatus::Done)
            .await
            .unwrap();
        let frontier2 = eng
            .task_frontier(&committed.dag_id)
            .await
            .unwrap();
        assert_eq!(frontier2.len(), 1);
        assert_eq!(frontier2[0].step_index, 1);
    }

    #[tokio::test]
    async fn task_frontier_missing_dag_errors() {
        let eng = InMemoryMemoryEngine::new();
        let err = eng
            .task_frontier(&DagId::new())
            .await
            .unwrap_err();
        assert!(matches!(err, MemoryError::NotFound(_)));
    }

    #[tokio::test]
    async fn task_update_unknown_task_errors() {
        let eng = InMemoryMemoryEngine::new();
        let err = eng
            .task_update(&TaskId::new(), TaskStatus::Done)
            .await
            .unwrap_err();
        assert!(matches!(err, MemoryError::NotFound(_)));
    }

    #[tokio::test]
    async fn export_docs_contains_memories_and_kg() {
        let eng = InMemoryMemoryEngine::new();
        eng.store_auto(make_entry("pattern X", MemoryKind::Pattern))
            .await
            .unwrap();
        eng.kg_upsert(
            make_entity("c1", "concept X", EntityKind::Concept),
            vec![MemoryRelation {
                from: "c1".to_string(),
                to: "c2".to_string(),
                kind: RelationKind::PartOf,
            }],
        )
        .await
        .unwrap();

        let scope = ExportScope {
            session_id: None,
            dag_id: None,
            include_relations: true,
        };
        let docs = eng.export_docs(&scope).await.unwrap();
        assert_eq!(docs.len(), 2);
        assert!(docs.iter().any(|d| d.heading == "Auto Memories"));
        assert!(docs.iter().any(|d| d.heading == "Knowledge Graph"));
        let kg = docs
            .iter()
            .find(|d| d.heading == "Knowledge Graph")
            .unwrap();
        assert!(kg.content.contains("Relations:"));
    }

    #[tokio::test]
    async fn export_dag_produces_dot() {
        let eng = InMemoryMemoryEngine::new();
        let plan = ProposedPlan {
            title: "t".into(),
            steps: vec![
                PlanStep {
                    text: "first".into(),
                    deps: vec![],
                },
                PlanStep {
                    text: "second".into(),
                    deps: vec![0],
                },
            ],
            truncated: false,
        };
        let committed = eng.task_commit_dag(&plan).await.unwrap();
        let dot = eng.export_dag(&committed.dag_id).await.unwrap();
        assert!(dot.starts_with("digraph plan"));
        assert!(dot.contains("t0 -> t1;"));
        assert!(dot.contains("first"));
    }

    #[tokio::test]
    async fn export_dag_missing_errors() {
        let eng = InMemoryMemoryEngine::new();
        let err = eng.export_dag(&DagId::new()).await.unwrap_err();
        assert!(matches!(err, MemoryError::NotFound(_)));
    }

    #[tokio::test]
    async fn load_project_memory_missing_returns_empty() {
        let tmp = std::env::temp_dir().join(format!(
            "alfred-mem-test-{}",
            uuid::Uuid::new_v4()
        ));
        let eng = InMemoryMemoryEngine::new();
        let pm = eng.load_project_memory(&tmp).await.unwrap();
        assert!(pm.sections.is_empty());
    }

    #[tokio::test]
    async fn load_project_memory_parses_claude_md() {
        let dir = std::env::temp_dir().join(format!(
            "alfred-mem-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("CLAUDE.md");
        std::fs::write(
            &path,
            "# Project\n\nThis is project context.\n\n## Rules\n\n- rule 1\n",
        )
        .unwrap();

        let eng = InMemoryMemoryEngine::new();
        let pm = eng.load_project_memory(&dir).await.unwrap();
        assert_eq!(pm.sections.len(), 2);
        assert_eq!(pm.sections[0].heading, "Project");
        assert_eq!(pm.sections[1].heading, "Rules");
        assert!(pm.sections[1].content.contains("rule 1"));

        let _ = std::fs::remove_dir_all(&dir);
    }



    #[tokio::test]
    async fn distill_extracts_pitfall_from_error_message() {
        let eng = InMemoryMemoryEngine::new();
        let messages = vec![
            Message {
                role: Role::User,
                content: vec![ContentBlock::Text("run test".to_string())],
                interrupted: false,
                metadata: None,
            },
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text(
                    "error: test failed because of missing import".to_string()
                )],
                interrupted: false,
                metadata: None,
            },
        ];
        let scope = scope(0.0, 10);
        let ids = eng.distill(&messages, &scope).await.unwrap();
        assert_eq!(ids.len(), 1);
        // 验证存入了 auto_mem
        let recalled = eng.recall_auto("error", &scope).await.unwrap();
        assert!(!recalled.is_empty());
    }

    #[tokio::test]
    async fn distill_extracts_decision_from_decision_message() {
        let eng = InMemoryMemoryEngine::new();
        let messages = vec![
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text(
                    "We decided to use tokio for async runtime".to_string()
                )],
                interrupted: false,
                metadata: None,
            },
        ];
        let scope = scope(0.0, 10);
        let ids = eng.distill(&messages, &scope).await.unwrap();
        assert_eq!(ids.len(), 1);
    }

    #[tokio::test]
    async fn distill_extracts_pattern_from_pattern_message() {
        let eng = InMemoryMemoryEngine::new();
        let messages = vec![
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text(
                    "The pattern we use is dependency injection".to_string()
                )],
                interrupted: false,
                metadata: None,
            },
        ];
        let scope = scope(0.0, 10);
        let ids = eng.distill(&messages, &scope).await.unwrap();
        assert_eq!(ids.len(), 1);
    }

    #[tokio::test]
    async fn distill_ignores_non_matching_messages() {
        let eng = InMemoryMemoryEngine::new();
        let messages = vec![
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text(
                    "Hello world, this is a normal message".to_string()
                )],
                interrupted: false,
                metadata: None,
            },
        ];
        let scope = scope(0.0, 10);
        let ids = eng.distill(&messages, &scope).await.unwrap();
        assert_eq!(ids.len(), 0);
    }

    #[tokio::test]
    async fn distill_empty_messages() {
        let eng = InMemoryMemoryEngine::new();
        let scope = scope(0.0, 10);
        let ids = eng.distill(&[], &scope).await.unwrap();
        assert_eq!(ids.len(), 0);
    }

    // ── SqliteMemoryEngine 测试 ──────────────────────────────

    #[tokio::test]
    async fn sqlite_store_and_recall_auto() {
        let eng = SqliteMemoryEngine::in_memory().unwrap();
        let entry = MemoryEntry {
            id: MemoryId::new(),
            kind: MemoryKind::Decision,
            content: "use SQLite for persistence".to_string(),
            source_session: SessionId::new(),
            confidence: 0.9,
            created_at: chrono::Utc::now(),
            level: alfred_proto::MemoryLevel::Session,
        };
        eng.store_auto(entry).await.unwrap();

        let scope = scope(0.0, 10);
        let results = eng.recall_auto("SQLite persistence", &scope).await.unwrap();
        assert!(!results.is_empty());
        assert!(results[0].content.contains("SQLite"));
    }

    #[tokio::test]
    async fn sqlite_kg_upsert_and_recall() {
        let eng = SqliteMemoryEngine::in_memory().unwrap();
        let entity = MemoryEntity {
            id: "test-entity-1".to_string(),
            kind: EntityKind::Decision,
            content: "adopted tree-sitter for parsing".to_string(),
            metadata: serde_json::json!({}),
        };
        eng.kg_upsert(entity, vec![]).await.unwrap();

        let scope = scope(0.0, 10);
        let results = eng.kg_scoped_recall("tree-sitter parsing", &scope).await.unwrap();
        assert!(!results.is_empty());
        assert!(results[0].entity.content.contains("tree-sitter"));
    }

    #[tokio::test]
    async fn sqlite_task_dag_commit_and_frontier() {
        let eng = SqliteMemoryEngine::in_memory().unwrap();
        let plan = ProposedPlan {
            title: "test plan".to_string(),
            steps: vec![
                alfred_proto::PlanStep { text: "step 1".to_string(), deps: vec![] },
                alfred_proto::PlanStep { text: "step 2".to_string(), deps: vec![0] },
            ],
            truncated: false,
        };
        let committed = eng.task_commit_dag(&plan).await.unwrap();
        assert_eq!(committed.steps_committed, 2);

        let frontier = eng.task_frontier(&committed.dag_id).await.unwrap();
        assert_eq!(frontier.len(), 1); // 只有 step 0 是 Ready
        assert!(frontier[0].deps.is_empty());
    }

    #[tokio::test]
    async fn sqlite_task_update() {
        let eng = SqliteMemoryEngine::in_memory().unwrap();
        let plan = ProposedPlan {
            title: "test".to_string(),
            steps: vec![alfred_proto::PlanStep { text: "only step".to_string(), deps: vec![] }],
            truncated: false,
        };
        let committed = eng.task_commit_dag(&plan).await.unwrap();
        let frontier = eng.task_frontier(&committed.dag_id).await.unwrap();
        let task_id = &frontier[0].id;

        eng.task_update(task_id, TaskStatus::Done).await.unwrap();

        let frontier_after = eng.task_frontier(&committed.dag_id).await.unwrap();
        assert!(frontier_after.is_empty()); // Done 的不在 frontier
    }

    #[tokio::test]
    async fn sqlite_export_dag() {
        let eng = SqliteMemoryEngine::in_memory().unwrap();
        let plan = ProposedPlan {
            title: "export test".to_string(),
            steps: vec![
                alfred_proto::PlanStep { text: "first".to_string(), deps: vec![] },
                alfred_proto::PlanStep { text: "second".to_string(), deps: vec![0] },
            ],
            truncated: false,
        };
        let committed = eng.task_commit_dag(&plan).await.unwrap();
        let dot = eng.export_dag(&committed.dag_id).await.unwrap();
        assert!(dot.contains("digraph plan"));
        assert!(dot.contains("first"));
        assert!(dot.contains("second"));
    }

    // ── Hierarchical CLAUDE.md loading ──

    #[tokio::test]
    async fn hierarchical_load_project_memory_nested_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let subdir = root.join("subdir");
        std::fs::create_dir_all(&subdir).unwrap();

        // Root CLAUDE.md
        std::fs::write(root.join("CLAUDE.md"), "# Root\nRoot project rules").unwrap();
        // Subdir CLAUDE.md (should override/append)
        std::fs::write(subdir.join("CLAUDE.md"), "# Sub\nSubdir specific rules").unwrap();

        let eng = InMemoryMemoryEngine::new();
        let pm = eng.load_project_memory(&subdir).await.unwrap();

        assert!(pm.sections.len() >= 2, "should load 2 CLAUDE.md files, got {}", pm.sections.len());
        // Root should be loaded first (root→cwd order)
        assert!(pm.sections[0].content.contains("Root project rules"));
        assert!(pm.sections[1].content.contains("Subdir specific rules"));
    }

    #[tokio::test]
    async fn hierarchical_load_project_memory_with_project_md() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let alfdir = root.join(".alfred").join("memory");
        std::fs::create_dir_all(&alfdir).unwrap();

        std::fs::write(root.join("CLAUDE.md"), "# Project\nMain rules").unwrap();
        std::fs::write(alfdir.join("PROJECT.md"), "# Memory\nCustom memory notes").unwrap();

        let eng = InMemoryMemoryEngine::new();
        let pm = eng.load_project_memory(root).await.unwrap();
        assert!(pm.sections.len() >= 2, "should load both CLAUDE.md and PROJECT.md");
    }

    #[tokio::test]
    async fn hierarchical_load_project_memory_no_files() {
        let tmp = tempfile::tempdir().unwrap();
        let eng = InMemoryMemoryEngine::new();
        let pm = eng.load_project_memory(tmp.path()).await.unwrap();
        assert!(pm.sections.is_empty(), "should return empty when no files found");
    }

    // ── max_level filtering ──

    #[tokio::test]
    async fn recall_auto_filters_by_max_level() {
        let eng = InMemoryMemoryEngine::new();

        // Store entries at different levels
        let session_entry = MemoryEntry {
            id: MemoryId::new(),
            kind: MemoryKind::Pattern,
            content: "session pattern".to_string(),
            source_session: SessionId::new(),
            confidence: 0.9,
            created_at: chrono::Utc::now(),
            level: alfred_proto::MemoryLevel::Session,
        };
        let project_entry = MemoryEntry {
            id: MemoryId::new(),
            kind: MemoryKind::Pattern,
            content: "project pattern".to_string(),
            source_session: SessionId::new(),
            confidence: 0.9,
            created_at: chrono::Utc::now(),
            level: alfred_proto::MemoryLevel::Project,
        };
        eng.store_auto(session_entry).await.unwrap();
        eng.store_auto(project_entry).await.unwrap();

        // max_level = Session → only session entries
        let scope_session = RecallScope {
            min_score: 0.0,
            decay_factor: 1.0,
            max_results: 100,
            max_level: Some(alfred_proto::MemoryLevel::Session),
        };
        let results = eng.recall_auto("pattern", &scope_session).await.unwrap();
        assert_eq!(results.len(), 1, "max_level=Session should return only session-level entries");
        assert!(results[0].content.contains("session pattern"));

        // max_level = Project → session + project entries
        let scope_project = RecallScope {
            min_score: 0.0,
            decay_factor: 1.0,
            max_results: 100,
            max_level: Some(alfred_proto::MemoryLevel::Project),
        };
        let results = eng.recall_auto("pattern", &scope_project).await.unwrap();
        assert_eq!(results.len(), 2, "max_level=Project should return session + project entries");

        // max_level = None → all entries
        let scope_all = RecallScope {
            min_score: 0.0,
            decay_factor: 1.0,
            max_results: 100,
            max_level: None,
        };
        let results = eng.recall_auto("pattern", &scope_all).await.unwrap();
        assert_eq!(results.len(), 2, "max_level=None should return all entries");
    }

    // ── MemoryConsolidator ──

    #[tokio::test]
    async fn consolidator_skips_when_insufficient_entries() {
        let eng: std::sync::Arc<dyn alfred_core::MemoryEngine> = std::sync::Arc::new(InMemoryMemoryEngine::new());
        let config = ConsolidatorConfig {
            interval_hours: 1,
            min_sessions: 10,
        };

        // Only 1 entry — below min_sessions
        eng.store_auto(make_entry("decision to use rust", MemoryKind::Decision)).await.unwrap();

        let result = consolidate(&eng, &config).await.unwrap();
        assert_eq!(result, 0, "should skip consolidation with insufficient entries");
    }

    #[tokio::test]
    async fn consolidator_promotes_high_frequency_patterns() {
        let eng: std::sync::Arc<dyn alfred_core::MemoryEngine> = std::sync::Arc::new(InMemoryMemoryEngine::new());
        let config = ConsolidatorConfig {
            interval_hours: 1,
            min_sessions: 3,
        };

        // Store 3 similar entries (same prefix) → should trigger promotion
        for _ in 0..3 {
            eng.store_auto(MemoryEntry {
                id: MemoryId::new(),
                kind: MemoryKind::Pattern,
                content: "pattern: use tokio for async runtime in all cases".to_string(),
                source_session: SessionId::new(),
                confidence: 0.5,
                created_at: chrono::Utc::now(),
                level: alfred_proto::MemoryLevel::Session,
            }).await.unwrap();
        }

        let result = consolidate(&eng, &config).await.unwrap();
        assert!(result >= 1, "should promote at least 1 high-frequency pattern, got {}", result);

        // Verify a Project-level entry was created (check across all entries)
        let scope_all = RecallScope {
            min_score: 0.0,
            decay_factor: 1.0,
            max_results: 100,
            max_level: None,
        };
        let recalled = eng.recall_auto("tokio", &scope_all).await.unwrap();
        let has_project = recalled.iter().any(|e| e.level == alfred_proto::MemoryLevel::Project);
        assert!(has_project, "should have at least one Project-level entry after promotion");
    }
}