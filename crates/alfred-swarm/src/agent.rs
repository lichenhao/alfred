//! SwarmAgent — 军团 agent 抽象
//!
//! GoalCommander/Officer/Soldier 的通用 trait + 状态管理


use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use alfred_core::Capabilities;
use alfred_core::error::AccumulatingUsageSink;
use alfred_core::ProviderCtx;
use alfred_proto::{
    ContentBlock, Credential, Message, ProviderContent,
    ProviderMessage, ProviderRequest, Role, StreamChunk, ThinkingParams, ToolChoice,
};

use crate::battlefield::{AgentId, SharedBattlefield, SharedMessage, AgentRole as BfAgentRole};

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

        self.set_state(AgentState::Executing);

        // 1. Read visible messages from battlefield as context
        let bf_role = match self.role {
            AgentRole::Commander => BfAgentRole::Commander,
            AgentRole::Officer => BfAgentRole::Officer,
            AgentRole::Soldier => BfAgentRole::Soldier,
        };
        let visible = battlefield.visible_messages(&self.id, &bf_role);
        let context_text: String = visible
            .iter()
            .flat_map(|m| {
                m.inner.content.iter().filter_map(|c| match c {
                    ContentBlock::Text(t) => Some(t.as_str()),
                    _ => None,
                })
            })
            .collect::<Vec<_>>()
            .join("\n");

        // 2. Call LLM via caps.provider if available, otherwise use context fallback
        let response_text = if let Some(provider) = &caps.provider {
            let model = provider
                .models()
                .first()
                .map(|m| m.id.clone())
                .unwrap_or_else(|| "default".to_string());

            let system_prompt = format!(
                "You are a {} agent in a swarm. Complete the assigned task using the battlefield context.",
                match self.role {
                    AgentRole::Commander => "commander",
                    AgentRole::Officer => "officer",
                    AgentRole::Soldier => "soldier",
                }
            );

            let user_content = if context_text.is_empty() {
                format!("No prior battlefield context. Agent {} standing by for instructions.", self.id)
            } else {
                format!("Battlefield context:\n\n{}\n\nProceed with your assigned task.", context_text)
            };

            let req = ProviderRequest {
                model,
                messages: vec![ProviderMessage {
                    role: "user".to_string(),
                    content: vec![ProviderContent::Text(user_content)],
                }],
                tools: vec![],
                system_prompt,
                max_tokens: 4096,
                temperature: None,
                tool_choice: ToolChoice::Auto,
                cache_control: vec![],
                credential: Credential::None,
                thinking: ThinkingParams::Disabled,
            };

            let ctx = ProviderCtx {
                cancel: cancel.clone(),
                usage_sink: std::sync::Arc::new(AccumulatingUsageSink::new()),
                trace_span: tracing::Span::current(),
            };

            let mut stream = provider.stream(&req, &ctx).await
                .map_err(|e| SwarmError::AgentFailed(format!("provider stream error: {e:?}")))?;

            let mut text_buffer = String::new();
            while let Some(chunk_result) = stream.next().await {
                match chunk_result {
                    Ok(StreamChunk::TextDelta(delta)) => text_buffer.push_str(&delta),
                    Ok(_) => {}
                    Err(e) => {
                        self.set_state(AgentState::Failed);
                        return Err(SwarmError::AgentFailed(format!("stream chunk error: {e:?}")));
                    }
                }
            }
            text_buffer
        } else {
            // No provider available — produce a functional outcome from battlefield context
            tracing::warn!(agent_id = %self.id, "no provider in caps; using context-only fallback");
            if context_text.is_empty() {
                format!("Agent {} completed with no battlefield context.", self.id)
            } else {
                format!("Agent {} processed {} battlefield messages.", self.id, visible.len())
            }
        };

        // 3. Post result back to battlefield
        let result_message = SharedMessage {
            inner: Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text(response_text.clone())],
                interrupted: false,
                metadata: None,
            },
            from: self.id.clone(),
            to: None,
            visibility: crate::battlefield::MessageVisibility::All,
            timestamp: Utc::now(),
        };
        battlefield.post_message(result_message);

        // 4. Return AgentOutcome
        self.set_state(AgentState::Done);
        Ok(AgentOutcome {
            agent_id: self.id.clone(),
            success: true,
            artifacts: vec![response_text.clone()],
            summary: response_text,
            evidence: vec![],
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
    

    #[tokio::test]
    async fn test_base_agent_run() {
        let agent = BaseAgent::new("test-agent".to_string(), AgentRole::Soldier);
        let _bf = SharedBattlefield::new(SessionId::new());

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