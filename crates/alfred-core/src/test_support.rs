//! Test support — test-only mock implementations of core traits
//!
//! This module is `#[cfg(test)]` only and not exported to production code.
//! Production code must inject real implementations via `Capabilities::builder()`.

#![cfg(test)]

use std::sync::Arc;
use async_trait::async_trait;

use crate::capability::{Capabilities, ConfigSource};
use crate::compactor::{Compactor, CompactError};
use crate::exec_env::ExecutionEnv;
use crate::fs::{FileSystem, FsError, FileMetadata};
use crate::mcp::EmptyMcpRegistry;
use crate::memory::MemoryEngine;
use crate::perception::NoopPerceptionEngine;
use crate::permission::PermissionEngine;
use crate::sandbox::{SandboxEngine, SandboxProfile, AccessMode};
use crate::session::SessionHandle;
use crate::shell::{Shell, ShellKind, ShellOpts, ShellOutput, ShellError};
use crate::trace::NullEventSink;
use crate::verification::NoopVerificationEngine;
use crate::CommandSpec;

use alfred_proto::{Message, PermissionDecision, PermissionError, PermissionRequest, PermissionRule, SessionError, SessionMode, SandboxError};

/// Build test capabilities with real in-memory implementations where possible
pub fn test_caps(session: Arc<dyn SessionHandle>) -> Capabilities {
    Capabilities::builder(
        Arc::new(TestFs),
        Arc::new(TestShell),
        Arc::new(TestExecEnv),
        session,
        Arc::new(TestPerm),
        Arc::new(TestSandbox),
        Arc::new(TestMemoryEngine::new()) as Arc<dyn MemoryEngine>,
        Arc::new(NoopPerceptionEngine),
        Arc::new(NoopVerificationEngine),
        Arc::new(EmptyMcpRegistry),
        Arc::new(TestCompactor) as Arc<dyn Compactor>,
        Arc::new(TestConfig),
        Arc::new(NullEventSink::new()),
    )
}

pub struct TestFs;
#[async_trait]
impl FileSystem for TestFs {
    async fn read(&self, p: &std::path::Path) -> Result<Vec<u8>, FsError> {
        std::fs::read(p).map_err(|e| FsError::Io(e.to_string()))
    }
    async fn write(&self, p: &std::path::Path, data: &[u8]) -> Result<(), FsError> {
        std::fs::write(p, data).map_err(|e| FsError::Io(e.to_string()))
    }
    async fn list(&self, d: &std::path::Path, _pat: &str) -> Result<Vec<std::path::PathBuf>, FsError> {
        let mut result = vec![];
        if let Ok(entries) = std::fs::read_dir(d) {
            for entry in entries.flatten() { result.push(entry.path()); }
        }
        Ok(result)
    }
    async fn exists(&self, p: &std::path::Path) -> bool { p.exists() }
    async fn metadata(&self, p: &std::path::Path) -> Result<FileMetadata, FsError> {
        let m = std::fs::metadata(p).map_err(|e| FsError::Io(e.to_string()))?;
        Ok(FileMetadata { size: m.len(), is_dir: m.is_dir(), is_read_only: m.permissions().readonly(), modified: m.modified().ok().map(|t| chrono::DateTime::<chrono::Utc>::from(t)) })
    }
}

pub struct TestShell;
#[async_trait]
impl Shell for TestShell {
    async fn execute(&self, cmd: &CommandSpec, _opts: &ShellOpts) -> Result<ShellOutput, ShellError> {
        let mut command = if cfg!(windows) {
            let mut c = tokio::process::Command::new("cmd");
            c.arg("/C").arg(&cmd.program).args(&cmd.args);
            c
        } else {
            let mut c = tokio::process::Command::new(&cmd.program);
            c.args(&cmd.args);
            c
        };
        let output = command.output().await
            .map_err(|e| ShellError::ExecutionFailed(format!("{}: {}", cmd.program, e)))?;
        Ok(ShellOutput {
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            exit_code: output.status.code().unwrap_or(-1),
            duration_ms: 0,
        })
    }
    fn supported_shells(&self) -> &[ShellKind] { &[ShellKind::Bash] }
}

pub struct TestExecEnv;
impl ExecutionEnv for TestExecEnv {
    fn cwd(&self) -> &std::path::Path { std::path::Path::new(".") }
    fn env_vars(&self) -> &std::collections::HashMap<String, String> {
        static EMPTY: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
        EMPTY.get_or_init(std::collections::HashMap::new)
    }
    fn platform(&self) -> crate::Platform {
        if cfg!(windows) { crate::Platform::Windows }
        else if cfg!(target_os = "macos") { crate::Platform::MacOS }
        else { crate::Platform::Linux }
    }
}

pub struct TestPerm;
#[async_trait]
impl PermissionEngine for TestPerm {
    async fn check(&self, _r: &PermissionRequest, _c: &Capabilities) -> Result<PermissionDecision, PermissionError> {
        Ok(PermissionDecision::Allow)
    }
    fn add_rule(&self, _r: PermissionRule) {}
    fn rules(&self) -> &[PermissionRule] { &[] }
}

pub struct TestSandbox;
#[async_trait]
impl SandboxEngine for TestSandbox {
    async fn validate_path(&self, _p: &std::path::Path, _m: AccessMode) -> Result<(), SandboxError> { Ok(()) }
    async fn validate_command(&self, _c: &CommandSpec) -> Result<(), SandboxError> { Ok(()) }
    async fn validate_network(&self, _h: &str) -> Result<(), SandboxError> { Ok(()) }
    fn platform_profile(&self) -> SandboxProfile { SandboxProfile::None }
}

pub struct TestConfig;
impl ConfigSource for TestConfig {
    fn get(&self, _k: &str) -> Option<serde_json::Value> { None }
}

/// Minimal test compactor — always says no compact needed
pub struct TestCompactor;

#[async_trait]
impl Compactor for TestCompactor {
    async fn should_compact(&self, _conv: &crate::session::Conversation, _budget: &alfred_proto::TokenBudget) -> bool {
        false
    }
    async fn compact(&self, _conv: &mut crate::session::Conversation, _caps: &Capabilities) -> Result<alfred_proto::Usage, CompactError> {
        Ok(alfred_proto::Usage::zero())
    }
    fn preserves_task_anchors(&self) -> bool { true }
}

/// Minimal in-memory MemoryEngine for tests.
/// Uses simple substring matching — sufficient for unit tests.
/// Production code should use `alfred_memory::InMemoryMemoryEngine` or `SqliteMemoryEngine`.
pub struct TestMemoryEngine {
    entries: parking_lot::RwLock<Vec<alfred_proto::MemoryEntry>>,
    entities: parking_lot::RwLock<Vec<alfred_proto::MemoryEntity>>,
    relations: parking_lot::RwLock<Vec<alfred_proto::MemoryRelation>>,
}

impl Default for TestMemoryEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TestMemoryEngine {
    pub fn new() -> Self {
        Self {
            entries: parking_lot::RwLock::new(Vec::new()),
            entities: parking_lot::RwLock::new(Vec::new()),
            relations: parking_lot::RwLock::new(Vec::new()),
        }
    }
}

use crate::memory::{ProjectMemory, DocSection};

#[async_trait]
impl MemoryEngine for TestMemoryEngine {
    async fn load_project_memory(&self, cwd: &std::path::Path) -> Result<ProjectMemory, alfred_proto::MemoryError> {
        let path = cwd.join("CLAUDE.md");
        if let Ok(content) = std::fs::read_to_string(&path) {
            Ok(ProjectMemory {
                sections: vec![DocSection {
                    heading: "Project".to_string(),
                    content,
                    source: "CLAUDE.md".to_string(),
                }],
                source_path: path,
            })
        } else {
            Ok(ProjectMemory { sections: vec![], source_path: path })
        }
    }
    async fn recall_auto(&self, query: &str, _scope: &alfred_proto::RecallScope) -> Result<Vec<alfred_proto::MemoryEntry>, alfred_proto::MemoryError> {
        let entries = self.entries.read();
        let q = query.to_lowercase();
        Ok(entries.iter().filter(|e| e.content.to_lowercase().contains(&q)).cloned().collect())
    }
    async fn store_auto(&self, mut entry: alfred_proto::MemoryEntry) -> Result<alfred_proto::MemoryId, alfred_proto::MemoryError> {
        entry.id = alfred_proto::MemoryId::new();
        let id = entry.id.clone();
        self.entries.write().push(entry);
        Ok(id)
    }
    async fn kg_query(&self, q: &alfred_proto::KgQuery) -> Result<alfred_proto::KgResult, alfred_proto::MemoryError> {
        let entities = self.entities.read();
        let ql = q.query.to_lowercase();
        let matched: Vec<alfred_proto::ScoredEntity> = entities.iter()
            .filter(|e| e.content.to_lowercase().contains(&ql))
            .map(|e| alfred_proto::ScoredEntity { entity: e.clone(), score: 1.0, matched_relations: vec![] })
            .collect();
        Ok(alfred_proto::KgResult { total: matched.len(), entities: matched })
    }
    async fn kg_upsert(&self, entity: alfred_proto::MemoryEntity, rels: Vec<alfred_proto::MemoryRelation>) -> Result<(), alfred_proto::MemoryError> {
        self.entities.write().push(entity);
        self.relations.write().extend(rels);
        Ok(())
    }
    async fn kg_scoped_recall(&self, query: &str, _scope: &alfred_proto::RecallScope) -> Result<Vec<alfred_proto::ScoredEntity>, alfred_proto::MemoryError> {
        let entities = self.entities.read();
        let q = query.to_lowercase();
        Ok(entities.iter()
            .filter(|e| e.content.to_lowercase().contains(&q))
            .map(|e| alfred_proto::ScoredEntity { entity: e.clone(), score: 1.0, matched_relations: vec![] })
            .collect())
    }
    async fn task_frontier(&self, _dag_id: &alfred_proto::DagId) -> Result<Vec<alfred_proto::TaskNode>, alfred_proto::MemoryError> {
        Ok(vec![])
    }
    async fn task_update(&self, _task_id: &alfred_proto::TaskId, _status: alfred_proto::TaskStatus) -> Result<(), alfred_proto::MemoryError> {
        Ok(())
    }
    async fn task_commit_dag(&self, plan: &alfred_proto::ProposedPlan) -> Result<alfred_proto::CommittedPlan, alfred_proto::MemoryError> {
        Ok(alfred_proto::CommittedPlan {
            dag_id: alfred_proto::DagId::new(),
            root_task_id: alfred_proto::TaskId::new(),
            steps_committed: plan.steps.len(),
            incomplete: false,
        })
    }
    async fn export_docs(&self, _scope: &alfred_proto::ExportScope) -> Result<Vec<DocSection>, alfred_proto::MemoryError> {
        Ok(vec![])
    }
    async fn export_dag(&self, _dag_id: &alfred_proto::DagId) -> Result<String, alfred_proto::MemoryError> {
        Ok(String::new())
    }
    async fn distill(&self, _messages: &[alfred_proto::Message], _scope: &alfred_proto::RecallScope) -> Result<Vec<alfred_proto::MemoryId>, alfred_proto::MemoryError> {
        Ok(vec![])
    }
}