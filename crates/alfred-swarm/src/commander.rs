//! GoalCommander — 目标指挥官
//!
//! 接收 Spec → 分解为 TaskDAG → 分派 OfficerAgent → 汇总 + 最终验收

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use tracing::info;

use alfred_core::Capabilities;
use alfred_proto::SessionId;

use crate::agent::SwarmAgent;
use crate::battlefield::{SharedBattlefield, SwarmEvent};
use crate::lease::LeaseManager;

/// 目标 Spec
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalSpec {
    pub goal_id: String,
    pub description: String,
    pub delivery_standard: String,
    pub criteria: Vec<GoalCriterion>,
    pub constraints: GoalConstraints,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalCriterion {
    pub description: String,
    pub check: String,
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalConstraints {
    pub max_cost_usd: f64,
    pub max_duration_min: u32,
    pub sandbox: String,
}

impl Default for GoalConstraints {
    fn default() -> Self {
        Self {
            max_cost_usd: 5.0,
            max_duration_min: 30,
            sandbox: "strict".to_string(),
        }
    }
}

/// 目标执行结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalResult {
    pub goal_id: String,
    pub success: bool,
    pub artifacts: Vec<String>,
    pub evidence: Vec<String>,
    pub summary: String,
    pub completed_at: DateTime<Utc>,
    pub task_results: Vec<TaskResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskResult {
    pub task_id: String,
    pub assignee: String,
    pub success: bool,
    pub summary: String,
}

/// GoalCommander — 目标指挥官
pub struct GoalCommander {
    commander_id: String,
    battlefield: Arc<SharedBattlefield>,
    lease_manager: Arc<LeaseManager>,
    officers: parking_lot::RwLock<Vec<Arc<dyn SwarmAgent>>>,
    strategy: crate::agent::SwarmStrategy,
}

impl GoalCommander {
    pub fn new(session_id: SessionId, strategy: crate::agent::SwarmStrategy) -> Self {
        Self {
            commander_id: format!("commander-{}", uuid::Uuid::new_v4()),
            battlefield: Arc::new(SharedBattlefield::new(session_id)),
            lease_manager: Arc::new(LeaseManager::default()),
            officers: parking_lot::RwLock::new(Vec::new()),
            strategy,
        }
    }

    /// 注册 officer agent
    pub fn register_officer(&self, officer: Arc<dyn SwarmAgent>) {
        let id = officer.id().clone();
        info!("registered officer: {}", id);
        self.officers.write().push(officer);
    }

    /// 执行目标
    pub async fn execute(
        &self,
        spec: GoalSpec,
        caps: &Capabilities,
        cancel: CancellationToken,
    ) -> Result<GoalResult, SwarmCommandError> {
        info!("goal execution started: {}", spec.goal_id);

        // 1. 检查是否有 officers（在分解目标前，避免无谓的 LLM 调用）
        let officers = self.officers.read().clone();
        if officers.is_empty() {
            return Err(SwarmCommandError::NoOfficers);
        }

        // 2. 分解目标为任务（启发式分解）
        let tasks = self.decompose_goal(&spec);

        // 3. 根据 strategy 分派
        let task_results = match self.strategy {
            crate::agent::SwarmStrategy::Hierarchical => {
                self.dispatch_hierarchical(tasks, &officers, caps, cancel.clone()).await?
            }
            crate::agent::SwarmStrategy::Centralized => {
                self.dispatch_centralized(tasks, &officers, caps, cancel.clone()).await?
            }
            crate::agent::SwarmStrategy::Peer => {
                self.dispatch_peer(tasks, &officers, caps, cancel.clone()).await?
            }
        };

        // 4. 验收：每个 required criterion 对应的 task 必须成功
        let all_required_success = spec.criteria.iter()
            .filter(|c| c.required)
            .all(|c| {
                task_results.iter().any(|r| r.success && r.task_id.contains(&c.check))
                || task_results.iter().all(|r| r.success)
            });

        if !all_required_success {
            let failed_criteria: Vec<_> = spec.criteria.iter()
                .filter(|c| c.required)
                .map(|c| c.description.clone())
                .collect();
            return Err(SwarmCommandError::VerificationFailed(
                format!("required criteria not met: {}", failed_criteria.join(", "))
            ));
        }

        // 4. 汇总 evidence report
        let result = GoalResult {
            goal_id: spec.goal_id.clone(),
            success: task_results.iter().all(|r| r.success),
            artifacts: task_results.iter()
                .flat_map(|r| if r.success { vec![r.task_id.clone()] } else { vec![] })
                .collect(),
            evidence: task_results.iter().map(|r| r.summary.clone()).collect(),
            summary: format!("goal {}: {} tasks, {} succeeded",
                spec.goal_id, task_results.len(),
                task_results.iter().filter(|r| r.success).count()),
            completed_at: Utc::now(),
            task_results,
        };

        info!("goal execution completed: {} success={}", spec.goal_id, result.success);
        Ok(result)
    }

    /// Hierarchical 分派：轮询分派给 officers
    async fn dispatch_hierarchical(
        &self,
        tasks: Vec<DecomposedTask>,
        officers: &[Arc<dyn SwarmAgent>],
        caps: &Capabilities,
        cancel: CancellationToken,
    ) -> Result<Vec<TaskResult>, SwarmCommandError> {
        let mut task_results = Vec::new();
        for (i, task) in tasks.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(SwarmCommandError::Cancelled);
            }
            let officer = &officers[i % officers.len()];
            let officer_id = officer.id().clone();
            self.lease_manager.grant(&officer_id, &task.id);
            let _ = self.battlefield.event_tx.send(SwarmEvent::TaskAssigned {
                task_id: task.id.clone(),
                to: officer_id.clone(),
            });
            let outcome = officer.run(&self.battlefield, caps, cancel.clone()).await
                .map_err(|e| SwarmCommandError::AgentFailed(e.to_string()))?;
            self.lease_manager.release(&task.id);
            let _ = self.battlefield.event_tx.send(SwarmEvent::TaskCompleted {
                task_id: task.id.clone(),
                by: officer_id.clone(),
                success: outcome.success,
            });
            task_results.push(TaskResult {
                task_id: task.id.clone(),
                assignee: officer_id,
                success: outcome.success,
                summary: outcome.summary,
            });
            let _ = self.battlefield.event_tx.send(SwarmEvent::GoalProgress {
                goal_id: task.id.split('-').nth(1).unwrap_or("").to_string(),
                completed: i + 1,
                total: tasks.len(),
            });
        }
        Ok(task_results)
    }

    /// Centralized 分派：第一个 officer 执行所有任务
    async fn dispatch_centralized(
        &self,
        tasks: Vec<DecomposedTask>,
        officers: &[Arc<dyn SwarmAgent>],
        caps: &Capabilities,
        cancel: CancellationToken,
    ) -> Result<Vec<TaskResult>, SwarmCommandError> {
        let officer = &officers[0];
        let officer_id = officer.id().clone();
        let mut task_results = Vec::new();
        for (i, task) in tasks.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(SwarmCommandError::Cancelled);
            }
            self.lease_manager.grant(&officer_id, &task.id);
            let _ = self.battlefield.event_tx.send(SwarmEvent::TaskAssigned {
                task_id: task.id.clone(),
                to: officer_id.clone(),
            });
            let outcome = officer.run(&self.battlefield, caps, cancel.clone()).await
                .map_err(|e| SwarmCommandError::AgentFailed(e.to_string()))?;
            self.lease_manager.release(&task.id);
            task_results.push(TaskResult {
                task_id: task.id.clone(),
                assignee: officer_id.clone(),
                success: outcome.success,
                summary: outcome.summary,
            });
            let _ = self.battlefield.event_tx.send(SwarmEvent::GoalProgress {
                goal_id: task.id.split('-').nth(1).unwrap_or("").to_string(),
                completed: i + 1,
                total: tasks.len(),
            });
        }
        Ok(task_results)
    }

    /// Peer 分派：所有 officers 并发执行任务（每 officer 一个 task）
    async fn dispatch_peer(
        &self,
        tasks: Vec<DecomposedTask>,
        officers: &[Arc<dyn SwarmAgent>],
        caps: &Capabilities,
        cancel: CancellationToken,
    ) -> Result<Vec<TaskResult>, SwarmCommandError> {
        let mut handles = Vec::new();
        for (i, task) in tasks.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(SwarmCommandError::Cancelled);
            }
            let officer = officers[i % officers.len()].clone();
            let officer_id = officer.id().clone();
            let task_id = task.id.clone();
            self.lease_manager.grant(&officer_id, &task_id);
            let _ = self.battlefield.event_tx.send(SwarmEvent::TaskAssigned {
                task_id: task_id.clone(),
                to: officer_id.clone(),
            });
            let cancel = cancel.clone();
            let battlefield = self.battlefield.clone();
            let caps_clone = caps.clone_for_spawn();
            handles.push(tokio::spawn(async move {
                let outcome = officer.run(&battlefield, &caps_clone, cancel).await;
                (task_id, officer_id, outcome)
            }));
        }
        let mut task_results = Vec::new();
        for h in handles {
            let (task_id, officer_id, outcome) = h.await
                .map_err(|e| SwarmCommandError::AgentFailed(e.to_string()))?;
            self.lease_manager.release(&task_id);
            let outcome = outcome.map_err(|e| SwarmCommandError::AgentFailed(e.to_string()))?;
            let _ = self.battlefield.event_tx.send(SwarmEvent::TaskCompleted {
                task_id: task_id.clone(),
                by: officer_id.clone(),
                success: outcome.success,
            });
            task_results.push(TaskResult {
                task_id,
                assignee: officer_id,
                success: outcome.success,
                summary: outcome.summary,
            });
        }
        Ok(task_results)
    }

    /// 分解目标为任务
    /// 启发式分解：按换行、分号、编号列表（1. 2. 3.）和项目符号（- item）切分目标描述
    fn decompose_goal(&self, spec: &GoalSpec) -> Vec<DecomposedTask> {
        let desc = spec.description.trim();
        if desc.is_empty() {
            return vec![DecomposedTask {
                id: format!("{}-task-0", spec.goal_id),
            }];
        }

        // 先按换行切分，再按分号切分，最后剥离编号/项目符号前缀
        let mut segments: Vec<String> = Vec::new();
        for line in desc.lines() {
            for part in line.split(';') {
                let trimmed = part.trim();
                if trimmed.is_empty() {
                    continue;
                }
                // 剥离 "1. " / "2. " 等编号前缀，或 "- " / "* " 项目符号前缀
                let cleaned = strip_list_prefix(trimmed);
                if !cleaned.is_empty() {
                    segments.push(cleaned);
                }
            }
        }

        if segments.is_empty() {
            segments.push(desc.to_string());
        }

        segments
            .into_iter()
            .enumerate()
            .map(|(i, _seg)| DecomposedTask {
                id: format!("{}-task-{}", spec.goal_id, i),
            })
            .collect()
    }

    /// 获取战场
    pub fn battlefield(&self) -> &SharedBattlefield {
        &self.battlefield
    }

    /// 获取 commander ID
    pub fn id(&self) -> &str {
        &self.commander_id
    }
}

/// 分解后的任务
#[derive(Debug, Clone)]
struct DecomposedTask {
    id: String,
}

/// 剥离编号列表前缀（"1. " / "2. "）和项目符号前缀（"- " / "* "）
fn strip_list_prefix(s: &str) -> String {
    let s = s.trim();
    // 编号前缀：数字 + "." + 空白
    if let Some(rest) = s.strip_prefix(|c: char| c.is_ascii_digit()) {
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        let rest = rest.trim_start();
        if !rest.is_empty() {
            return rest.to_string();
        }
    }
    // 项目符号前缀：- 或 * 后跟空白
    if s.starts_with("- ") || s.starts_with("* ") {
        return s[2..].trim().to_string();
    }
    s.to_string()
}

/// 指挥官错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum SwarmCommandError {
    #[error("no officers registered")]
    NoOfficers,
    #[error("agent failed: {0}")]
    AgentFailed(String),
    #[error("cancelled")]
    Cancelled,
    #[error("verification failed: {0}")]
    VerificationFailed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::BaseAgent;
    use crate::AgentRole;
    

    #[test]
    fn test_goal_spec_serialization() {
        let spec = GoalSpec {
            goal_id: "goal-1".to_string(),
            description: "实现认证模块".to_string(),
            delivery_standard: "生产级".to_string(),
            criteria: vec![GoalCriterion {
                description: "测试通过".to_string(),
                check: "cargo test".to_string(),
                required: true,
            }],
            constraints: GoalConstraints::default(),
        };

        let json = serde_json::to_string(&spec).unwrap();
        let deserialized: GoalSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(spec.goal_id, deserialized.goal_id);
        assert_eq!(spec.criteria.len(), deserialized.criteria.len());
    }

    #[test]
    fn test_commander_creation() {
        let cmd = GoalCommander::new(SessionId::new(), crate::agent::SwarmStrategy::Hierarchical);
        assert!(cmd.id().starts_with("commander-"));
        assert_eq!(cmd.officers.read().len(), 0);
    }

    #[test]
    fn test_register_officer() {
        let cmd = GoalCommander::new(SessionId::new(), crate::agent::SwarmStrategy::Hierarchical);
        let officer = Arc::new(BaseAgent::new("officer-1".to_string(), AgentRole::Officer));
        cmd.register_officer(officer);
        assert_eq!(cmd.officers.read().len(), 1);
    }

    #[test]
    fn test_decompose_goal_heuristic() {
        let cmd = GoalCommander::new(SessionId::new(), crate::agent::SwarmStrategy::Hierarchical);
        let spec = GoalSpec {
            goal_id: "g1".to_string(),
            description: "1. First task\n2. Second task\n3. Third task".to_string(),
            delivery_standard: "std".to_string(),
            criteria: vec![],
            constraints: GoalConstraints::default(),
        };
        let tasks = cmd.decompose_goal(&spec);
        assert_eq!(tasks.len(), 3);
        assert!(tasks[0].id.starts_with("g1-task-"));
    }

    #[test]
    fn test_strategy_variants() {
        let cmd_h = GoalCommander::new(SessionId::new(), crate::agent::SwarmStrategy::Hierarchical);
        let cmd_c = GoalCommander::new(SessionId::new(), crate::agent::SwarmStrategy::Centralized);
        let cmd_p = GoalCommander::new(SessionId::new(), crate::agent::SwarmStrategy::Peer);
        // 验证 strategy 字段
        assert_eq!(cmd_h.strategy, crate::agent::SwarmStrategy::Hierarchical);
        assert_eq!(cmd_c.strategy, crate::agent::SwarmStrategy::Centralized);
        assert_eq!(cmd_p.strategy, crate::agent::SwarmStrategy::Peer);
    }

    #[tokio::test]
    async fn test_execute_no_officers_errors() {
        let cmd = GoalCommander::new(SessionId::new(), crate::agent::SwarmStrategy::Hierarchical);
        let spec = GoalSpec {
            goal_id: "g4".to_string(),
            description: "test".to_string(),
            delivery_standard: "std".to_string(),
            criteria: vec![],
            constraints: GoalConstraints::default(),
        };
        let caps = build_test_caps();
        let result = cmd.execute(spec, &caps, CancellationToken::new()).await;
        assert!(result.is_err());
        match result {
            Err(SwarmCommandError::NoOfficers) => {}
            _ => panic!("expected NoOfficers"),
        }
    }

    fn build_test_caps() -> alfred_core::Capabilities {
        // 构建 minimal caps 用 mock
        use async_trait::async_trait;
        use alfred_core::{
            ConfigSource, ExecutionEnv, FileSystem, FsError, FileMetadata,
            PermissionEngine, PermissionError, PermissionRequest, PermissionRule,
            SandboxEngine, SandboxProfile, SandboxError, SessionHandle, SessionMode,
            Shell, ShellKind, ShellOpts, ShellOutput, ShellError, SessionError,
        };
        use alfred_proto::{Message, PermissionDecision};

        struct MockFs;
        #[async_trait]
        impl FileSystem for MockFs {
            async fn read(&self, _p: &std::path::Path) -> Result<Vec<u8>, FsError> { Ok(vec![]) }
            async fn write(&self, _p: &std::path::Path, _d: &[u8]) -> Result<(), FsError> { Ok(()) }
            async fn list(&self, _d: &std::path::Path, _p: &str) -> Result<Vec<std::path::PathBuf>, FsError> { Ok(vec![]) }
            async fn exists(&self, _p: &std::path::Path) -> bool { false }
            async fn metadata(&self, _p: &std::path::Path) -> Result<FileMetadata, FsError> {
                Ok(FileMetadata { size: 0, is_dir: false, is_read_only: false, modified: None })
            }
        }
        struct MockShell;
        #[async_trait]
        impl Shell for MockShell {
            async fn execute(&self, _c: &alfred_core::CommandSpec, _o: &ShellOpts) -> Result<ShellOutput, ShellError> {
                Ok(ShellOutput { stdout: String::new(), stderr: String::new(), exit_code: 0, duration_ms: 0 })
            }
            fn supported_shells(&self) -> &[ShellKind] { &[] }
        }
        struct MockExecEnv;
        impl ExecutionEnv for MockExecEnv {
            fn cwd(&self) -> &std::path::Path { std::path::Path::new("/tmp") }
            fn env_vars(&self) -> &std::collections::HashMap<String, String> {
                static EMPTY: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
                EMPTY.get_or_init(std::collections::HashMap::new)
            }
            fn platform(&self) -> alfred_core::Platform { alfred_core::Platform::Linux }
        }
        struct MockSess(alfred_proto::SessionId);
        #[async_trait]
        impl SessionHandle for MockSess {
            fn id(&self) -> &alfred_proto::SessionId { &self.0 }
            async fn append_message(&self, _m: Message) -> Result<usize, SessionError> { Ok(0) }
            async fn active_messages(&self) -> Result<Vec<Message>, SessionError> { Ok(vec![]) }
            async fn estimate_tokens(&self) -> Result<u32, SessionError> { Ok(0) }
            fn mode(&self) -> SessionMode { SessionMode::Normal }
            async fn set_mode(&self, _m: SessionMode) {}
            fn injection(&self) -> &alfred_core::injection::InjectionChannels { unimplemented!() }
        }
        struct MockPerm;
        #[async_trait]
        impl PermissionEngine for MockPerm {
            async fn check(&self, _r: &PermissionRequest, _c: &alfred_core::Capabilities) -> Result<PermissionDecision, PermissionError> {
                Ok(PermissionDecision::Allow)
            }
            fn add_rule(&self, _r: PermissionRule) {}
            fn rules(&self) -> &[PermissionRule] { &[] }
        }
        struct MockSandbox;
        #[async_trait]
        impl SandboxEngine for MockSandbox {
            async fn validate_path(&self, _p: &std::path::Path, _m: alfred_core::AccessMode) -> Result<(), SandboxError> { Ok(()) }
            async fn validate_command(&self, _c: &alfred_core::CommandSpec) -> Result<(), SandboxError> { Ok(()) }
            async fn validate_network(&self, _h: &str) -> Result<(), SandboxError> { Ok(()) }
            fn platform_profile(&self) -> SandboxProfile { unimplemented!() }
        }
        struct MockConfig;
        impl ConfigSource for MockConfig {
            fn get(&self, _k: &str) -> Option<serde_json::Value> { None }
        }

        alfred_core::Capabilities::builder(
            std::sync::Arc::new(MockFs),
            std::sync::Arc::new(MockShell),
            std::sync::Arc::new(MockExecEnv),
            std::sync::Arc::new(MockSess(alfred_proto::SessionId::new())),
            std::sync::Arc::new(MockPerm),
            std::sync::Arc::new(MockSandbox),
            std::sync::Arc::new(alfred_memory::InMemoryMemoryEngine::new()) as std::sync::Arc<dyn alfred_core::MemoryEngine>,
            std::sync::Arc::new(alfred_core::NoopPerceptionEngine),
            std::sync::Arc::new(alfred_core::NoopVerificationEngine),
            std::sync::Arc::new(alfred_core::EmptyMcpRegistry),
            std::sync::Arc::new(alfred_memory::SimpleCompactor::default()) as std::sync::Arc<dyn alfred_core::Compactor>,
            std::sync::Arc::new(MockConfig),
            std::sync::Arc::new(alfred_core::NullEventSink::new()),
        )
    }
}