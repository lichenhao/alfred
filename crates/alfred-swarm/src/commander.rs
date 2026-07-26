//! GoalCommander — 目标指挥官
//!
//! 接收 Spec → 分解为 TaskDAG → 分派 OfficerAgent → 汇总 + 最终验收

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use alfred_core::Capabilities;
use alfred_proto::{AcceptanceSpec, SessionId};

use crate::agent::{AgentOutcome, SwarmAgent, AgentRole};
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

        // 1. 分解目标为任务（简化：单任务）
        let tasks = self.decompose_goal(&spec);

        // 2. 分派给 officers
        let officers = self.officers.read().clone();
        if officers.is_empty() {
            return Err(SwarmCommandError::NoOfficers);
        }

        let mut task_results = Vec::new();

        // 简化：轮询分派
        for (i, task) in tasks.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(SwarmCommandError::Cancelled);
            }

            let officer = &officers[i % officers.len()];
            let officer_id = officer.id().clone();

            // 授予租约
            self.lease_manager.grant(&officer_id, &task.id);

            let _ = self.battlefield.event_tx.send(SwarmEvent::TaskAssigned {
                task_id: task.id.clone(),
                to: officer_id.clone(),
            });

            // 执行
            let outcome = officer.run(&self.battlefield, caps, cancel.clone()).await
                .map_err(|e| SwarmCommandError::AgentFailed(e.to_string()))?;

            // 释放租约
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

            // 进度报告
            let _ = self.battlefield.event_tx.send(SwarmEvent::GoalProgress {
                goal_id: spec.goal_id.clone(),
                completed: i + 1,
                total: tasks.len(),
            });
        }

        // 3. 验收（简化：所有任务成功即通过）
        let all_success = task_results.iter().all(|r| r.success);

        // 4. 汇总
        let result = GoalResult {
            goal_id: spec.goal_id.clone(),
            success: all_success,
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

    /// 分解目标为任务（简化：单任务）
    fn decompose_goal(&self, spec: &GoalSpec) -> Vec<DecomposedTask> {
        vec![DecomposedTask {
            id: format!("task-{}-1", spec.goal_id),
            description: spec.description.clone(),
            acceptance: spec.criteria.iter()
                .map(|c| alfred_proto::Criterion {
                    description: c.description.clone(),
                    check_name: c.check.clone(),
                    required: c.required,
                })
                .collect(),
        }]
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
    description: String,
    acceptance: Vec<alfred_proto::Criterion>,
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
    use alfred_core::Capabilities;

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
    fn test_decompose_goal() {
        let cmd = GoalCommander::new(SessionId::new(), crate::agent::SwarmStrategy::Hierarchical);
        let spec = GoalSpec {
            goal_id: "g1".to_string(),
            description: "test".to_string(),
            delivery_standard: "std".to_string(),
            criteria: vec![],
            constraints: GoalConstraints::default(),
        };
        let tasks = cmd.decompose_goal(&spec);
        assert_eq!(tasks.len(), 1);
        assert!(tasks[0].id.starts_with("task-g1"));
    }
}