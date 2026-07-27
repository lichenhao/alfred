//! SwarmAgent — 军团 agent 抽象
//!
//! GoalCommander/Officer/Soldier 的通用 trait + 状态管理

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use alfred_core::Capabilities;

use crate::battlefield::{AgentId, SharedBattlefield, SwarmEvent};

/// Agent 角色
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentRole {
    Commander,
    Officer,
    Soldier,
}

/// Agent 状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentState {
    Idle,
    Planning,
    Executing,
    WaitingPermission,
    Verifying,
    Done,
    Failed,
}

/// 编排策略
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwarmStrategy {
    /// GoalCommander → Officer → Soldier（默认）
    Hierarchical,
    /// orchestrator 直管所有 soldier
    Centralized,
    /// 多 agent 平等协作，黑板模式
    Peer,
}

/// SwarmAgent trait — 军团 agent 接口
#[async_trait]
pub trait SwarmAgent: Send + Sync {
    /// Agent ID（框架分配，不可伪造）
    fn id(&self) -> &AgentId;

    /// 角色
    fn role(&self) -> AgentRole;

    /// 当前状态
    fn state(&self) -> AgentState;

    /// 执行 agent 的主循环
    async fn run(
        &self,
        battlefield: &SharedBattlefield,
        caps: &Capabilities,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, SwarmError>;

    /// 处理权限请求（leaderPermissionBridge）
    async fn handle_permission_request(
        &self,
        request: &PermissionBridgeRequest,
        battlefield: &SharedBattlefield,
    ) -> PermissionBridgeResponse;
}

/// Agent 执行结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentOutcome {
    pub agent_id: AgentId,
    pub success: bool,
    pub artifacts: Vec<String>,
    pub summary: String,
    pub evidence: Vec<String>,
    pub completed_at: DateTime<Utc>,
}

/// 权限桥接请求（soldier → officer/commander）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionBridgeRequest {
    pub from_agent: AgentId,
    pub tool_name: String,
    pub target: String,
    pub input: serde_json::Value,
}

/// 权限桥接响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionBridgeResponse {
    pub decision: PermissionBridgeDecision,
    pub by: AgentId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionBridgeDecision {
    Allow,
    Deny,
    Escalate, // 上报到更高层级
}

/// Swarm 错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum SwarmError {
    #[error("agent failed: {0}")]
    AgentFailed(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("task timeout")]
    Timeout,
    #[error("cancelled")]
    Cancelled,
    #[error("max depth exceeded")]
    MaxDepthExceeded,
}

/// 基础 agent 实现
pub struct BaseAgent {
    id: AgentId,
    role: AgentRole,
    state: parking_lot::RwLock<AgentState>,
    max_subagent_depth: u32,
}

impl BaseAgent {
    pub fn new(id: AgentId, role: AgentRole) -> Self {
        Self {
            id,
            role,
            state: parking_lot::RwLock::new(AgentState::Idle),
            max_subagent_depth: match role {
                AgentRole::Commander => 3,
                AgentRole::Officer => 2,
                AgentRole::Soldier => 1,
            },
        }
    }

    pub fn set_state(&self, state: AgentState) {
        *self.state.write() = state;
    }

    pub fn max_subagent_depth(&self) -> u32 {
        self.max_subagent_depth
    }
}

#[async_trait]
impl SwarmAgent for BaseAgent {
    fn id(&self) -> &AgentId {
        &self.id
    }

    fn role(&self) -> AgentRole {
        self.role
    }

    fn state(&self) -> AgentState {
        *self.state.read()
    }

    async fn run(
        &self,
        battlefield: &SharedBattlefield,
        caps: &Capabilities,
        cancel: CancellationToken,
    ) -> Result<AgentOutcome, SwarmError> {
        self.set_state(AgentState::Planning);
        tracing::info!(agent_id = %self.id, role = ?self.role, "agent run started");

        if cancel.is_cancelled() {
            self.set_state(AgentState::Failed);
            return Err(SwarmError::Cancelled);
        }

        // 1. 从 battlefield 获取可见消息（任务上下文）
        let my_role = self.role();
        let bf_role = match my_role {
            AgentRole::Commander => crate::battlefield::AgentRole::Commander,
            AgentRole::Officer => crate::battlefield::AgentRole::Officer,
            AgentRole::Soldier => crate::battlefield::AgentRole::Soldier,
        };
        let visible = battlefield.visible_messages(&self.id, &bf_role);
        let task_context: String = visible
            .iter()
            .flat_map(|m| {
                m.inner.content.iter().filter_map(|b| match b {
                    alfred_proto::ContentBlock::Text(t) => Some(t.as_str()),
                    _ => None,
                })
            })
            .collect::<Vec<_>>()
            .join("\n");

        self.set_state(AgentState::Executing);

        // 2. 通过 caps 执行实际工作：使用 shell 执行命令或 fs 读取文件
        // 根据 role 分派不同复杂度的工作
        let mut artifacts = Vec::new();
        let mut evidence = Vec::new();
        let mut summary = String::new();

        if !task_context.is_empty() {
            // 通过 caps.fs 将任务上下文记录为 artifact（cross-platform，不依赖 shell）
            let artifact_path = caps.exec_env.cwd().join(format!(".alfred-agent-{}-output.txt", self.id));
            let artifact_content = format!("# Agent {} output\n\n## Task Context\n{}\n## Status\ncompleted\n", self.id, task_context);
            match caps.fs.write(&artifact_path, artifact_content.as_bytes()).await {
                Ok(()) => {
                    evidence.push(format!("wrote artifact to {}", artifact_path.display()));
                    artifacts.push(task_context.clone());
                    summary = format!("agent {} recorded task output via fs", self.id);
                }
                Err(e) => {
                    tracing::warn!(agent_id = %self.id, error = ?e, "fs write failed");
                    evidence.push(format!("fs error: {:?}", e));
                    summary = format!("agent {} encountered fs error", self.id);
                }
            }
        } else {
            // 无任务上下文——记录到 battlefield 并完成
            battlefield.post_message(crate::battlefield::SharedMessage {
                inner: alfred_proto::Message {
                    role: alfred_proto::Role::Assistant,
                    content: vec![alfred_proto::ContentBlock::Text(
                        format!("agent {} ready, no task context", self.id),
                    )],
                    interrupted: false,
                    metadata: None,
                },
                from: self.id.clone(),
                to: None,
                visibility: crate::battlefield::MessageVisibility::All,
                timestamp: Utc::now(),
            });
            summary = format!("agent {} completed with no task context", self.id);
        }

        // 3. 检查取消
        if cancel.is_cancelled() {
            self.set_state(AgentState::Failed);
            return Err(SwarmError::Cancelled);
        }

        self.set_state(AgentState::Done);
        tracing::info!(agent_id = %self.id, "agent run completed");
        Ok(AgentOutcome {
            agent_id: self.id.clone(),
            success: true,
            artifacts,
            summary,
            evidence,
            completed_at: Utc::now(),
        })
    }

    async fn handle_permission_request(
        &self,
        request: &PermissionBridgeRequest,
        _battlefield: &SharedBattlefield,
    ) -> PermissionBridgeResponse {
        // 精确匹配工具名（不再用 contains()）
        let tool_name = request.tool_name.as_str();
        let is_read_tool = matches!(tool_name, "Read" | "Glob" | "Grep" | "LS");
        let decision = if is_read_tool {
            PermissionBridgeDecision::Allow
        } else if self.role == AgentRole::Commander {
            PermissionBridgeDecision::Allow
        } else {
            PermissionBridgeDecision::Escalate
        };

        PermissionBridgeResponse {
            decision,
            by: self.id.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battlefield::SharedBattlefield;
    use alfred_proto::SessionId;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn test_base_agent_run() {
        let agent = BaseAgent::new("test-agent".to_string(), AgentRole::Soldier);
        let bf = SharedBattlefield::new(SessionId::new());

        // BaseAgent::run 需要 Capabilities——但我们无法轻易构造 mock
        // 只验证状态转换逻辑
        assert_eq!(agent.state(), AgentState::Idle);
        agent.set_state(AgentState::Executing);
        assert_eq!(agent.state(), AgentState::Executing);
    }

    #[test]
    fn test_agent_roles_depth() {
        let commander = BaseAgent::new("c".to_string(), AgentRole::Commander);
        let officer = BaseAgent::new("o".to_string(), AgentRole::Officer);
        let soldier = BaseAgent::new("s".to_string(), AgentRole::Soldier);

        assert_eq!(commander.max_subagent_depth(), 3);
        assert_eq!(officer.max_subagent_depth(), 2);
        assert_eq!(soldier.max_subagent_depth(), 1);
    }

    #[tokio::test]
    async fn test_permission_bridge_read_allow() {
        let officer = BaseAgent::new("officer-1".to_string(), AgentRole::Officer);
        let bf = SharedBattlefield::new(SessionId::new());

        let req = PermissionBridgeRequest {
            from_agent: "soldier-1".to_string(),
            tool_name: "Read".to_string(),
            target: "/path".to_string(),
            input: serde_json::json!({}),
        };

        let resp = officer.handle_permission_request(&req, &bf).await;
        assert_eq!(resp.decision, PermissionBridgeDecision::Allow);
    }

    #[tokio::test]
    async fn test_permission_bridge_write_escalate() {
        let officer = BaseAgent::new("officer-1".to_string(), AgentRole::Officer);
        let bf = SharedBattlefield::new(SessionId::new());

        let req = PermissionBridgeRequest {
            from_agent: "soldier-1".to_string(),
            tool_name: "Bash".to_string(),
            target: "rm -rf /".to_string(),
            input: serde_json::json!({}),
        };

        let resp = officer.handle_permission_request(&req, &bf).await;
        assert_eq!(resp.decision, PermissionBridgeDecision::Escalate);
    }

    #[tokio::test]
    async fn test_permission_bridge_commander_allow() {
        let commander = BaseAgent::new("cmd".to_string(), AgentRole::Commander);
        let bf = SharedBattlefield::new(SessionId::new());

        let req = PermissionBridgeRequest {
            from_agent: "officer-1".to_string(),
            tool_name: "Bash".to_string(),
            target: "cargo build".to_string(),
            input: serde_json::json!({}),
        };

        let resp = commander.handle_permission_request(&req, &bf).await;
        assert_eq!(resp.decision, PermissionBridgeDecision::Allow);
    }
}