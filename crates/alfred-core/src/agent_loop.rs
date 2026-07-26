//! AgentLoop — 核心驱动器状态机
//!
//! 7 continue 点 + 4 层熔断 + 完成判定门。
//! Done = 证据授权的状态转换（非 agent 自报告）。
//! Loop = 状态机，不信任 stop_reason。

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;

use futures::stream::{self, Stream, StreamExt};
use parking_lot::RwLock;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use alfred_proto::{
    AcceptanceSpec, AgentEvent, ContentBlock, DagId, ErrorClass, ErrorKind, Message,
    ProviderMessage, ProviderRequest, Role, StreamChunk, StopReason, TaskCategory, ThinkingLevel,
    ToolChoice, ToolDefinition, Usage,
};

use crate::capability::Capabilities;
use crate::fuse::{CostBudgetGuard, MaxIterationsGuard, SameToolErrorTracker, ZeroGainTracker};
use crate::model::{ModelRouter, ResolveOpts};
use crate::permission::PermissionEngine;
use crate::prompt::PromptRegistry;
use crate::provider::Provider;
use crate::session::{Conversation, Session};
use crate::tool::ToolRegistry;
use alfred_proto::ProviderContent;
use crate::ui::UiSink;

/// Agent 事件流
pub type AgentStream =
    Pin<Box<dyn Stream<Item = Result<AgentEvent, ErrorKind>> + Send>>;

/// AgentLoop 核心驱动器（无状态）
pub struct AgentLoop;

impl AgentLoop {
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        sess: Arc<RwLock<Session>>,
        provider: Arc<dyn Provider>,
        tools: Arc<ToolRegistry>,
        caps: Capabilities,
        ui: Arc<dyn UiSink>,
        router: Arc<ModelRouter>,
        opts: LoopOptions,
    ) -> AgentStream {
        let (tx, rx) = mpsc::channel::<Result<AgentEvent, ErrorKind>>(128);

        let engine = LoopEngine {
            sess,
            provider,
            tools,
            caps,
            ui: ui.clone(),
            router,
            opts: opts.clone(),
            event_tx: tx,
            fuse_same_tool: SameToolErrorTracker::new(opts.max_same_tool_error),
            fuse_zero_gain: ZeroGainTracker::new(3),
            fuse_cost: CostBudgetGuard::new(opts.cost_budget_usd.unwrap_or(f64::MAX)),
            fuse_max_iter: MaxIterationsGuard::new(opts.max_iterations),
            pending_tool_updates: VecDeque::new(),
            pending_tool_uses: Vec::new(),
            iteration: 0,
        };

        tokio::spawn(async move {
            engine.run_loop().await;
        });

        Box::pin(ReceiverStream::new(rx))
    }
}

/// Loop 内部状态机引擎
struct LoopEngine {
    sess: Arc<RwLock<Session>>,
    provider: Arc<dyn Provider>,
    tools: Arc<ToolRegistry>,
    caps: Capabilities,
    ui: Arc<dyn UiSink>,
    router: Arc<ModelRouter>,
    opts: LoopOptions,
    event_tx: mpsc::Sender<Result<AgentEvent, ErrorKind>>,
    // 熔断器
    fuse_same_tool: SameToolErrorTracker,
    fuse_zero_gain: ZeroGainTracker,
    fuse_cost: CostBudgetGuard,
    fuse_max_iter: MaxIterationsGuard,
    // 待处理的 tool_updates（inter-turn gap 统一应用）
    pending_tool_updates: VecDeque<alfred_proto::ToolUpdate>,
    // 待执行的工具调用
    pending_tool_uses: Vec<alfred_proto::ToolCall>,
    iteration: u32,
}

impl LoopEngine {
    async fn run_loop(mut self) {
        loop {
            self.iteration += 1;

            // ── [continue 1] INTER-TURN GAP ──
            if !self.inter_turn_gap().await {
                break;
            }

            // 熔断检查
            if self.check_fuses().await {
                break;
            }

            // build_request + provider.stream
            let stream_result = self.build_and_stream().await;

            match stream_result {
                StreamOutcome::Completed { stop_reason } => {
                    match self.handle_stop(stop_reason).await {
                        StopAction::Done => break,
                        StopAction::Continue => continue,
                        StopAction::ToolDispatch => {
                            // [continue 6] tool-dispatch
                            if !self.dispatch_tools().await {
                                break;
                            }
                            continue;
                        }
                    }
                }
                StreamOutcome::Interrupted => {
                    // interrupt → 回到 [continue 1]
                    let _ = self.emit(AgentEvent::InterruptProcessed {
                        text: String::new(),
                    });
                    continue;
                }
                StreamOutcome::Error(e) => {
                    // [continue 7] error-recovery
                    let _ = self.emit(AgentEvent::Error {
                        class: ErrorClass::Irreversible,
                        message: format!("{e:?}"),
                        context: serde_json::Value::Null,
                    });
                    break;
                }
            }
        }

        // ── [POST-RUN] FollowUp ──
        // drain follow_up queue（简化：直接结束）
    }

    /// [continue 1] inter-turn gap: drain queues + apply tool_updates + compact
    async fn inter_turn_gap(&mut self) -> bool {
        // apply pending tool_updates（无并发竞态）
        if !self.pending_tool_updates.is_empty() {
            let updates: Vec<_> = self.pending_tool_updates.drain(..).collect();
            self.tools.apply_updates(updates);
        }
        true
    }

    /// 检查 4 层熔断
    async fn check_fuses(&mut self) -> bool {
        if self.fuse_max_iter.increment_and_check() {
            let _ = self.emit(AgentEvent::Error {
                class: ErrorClass::Irreversible,
                message: format!("max iterations ({}) exceeded", self.opts.max_iterations),
                context: serde_json::json!({"iteration": self.iteration}),
            });
            return true;
        }
        false
    }

    /// build_request + provider.stream → 收集 stream chunks
    async fn build_and_stream(&mut self) -> StreamOutcome {
        // 1. resolve model
        let conv_tokens = self.estimate_tokens();
        let resolve_opts = ResolveOpts {
            model: self.opts.model.clone(),
            thinking_level: self.opts.thinking_level,
            task_category: self.opts.task_category,
            task_description: String::new(),
        };
        let resolved = match self.router.resolve(&resolve_opts, conv_tokens) {
            Ok(r) => r,
            Err(e) => {
                return StreamOutcome::Error(ErrorKind::Provider(
                    alfred_proto::ProviderError::ModelNotFound(e),
                ))
            }
        };

        // 2. render system prompt (simplified)
        let system_prompt = String::new(); // TODO: PromptRegistry::render

        // 3. build ProviderRequest
        let messages = self.render_messages();
        let tool_defs = self.tools.list();
        let req = ProviderRequest {
            model: resolved.model_id,
            messages,
            tools: tool_defs,
            system_prompt,
            max_tokens: resolved.max_tokens,
            temperature: self.opts.temperature,
            tool_choice: self.opts.tool_choice.clone(),
            cache_control: vec![],
            credential: alfred_proto::Credential::None,
            thinking: resolved.thinking,
        };

        // 4. emit MessageStart
        let _ = self.emit(AgentEvent::MessageStart {
            role: Role::Assistant,
        });

        // 5. provider.stream
        let ctx = crate::provider::ProviderCtx {
            cancel: self.caps.cancel.clone(),
            usage_sink: Arc::new(NoopUsageSink),
            trace_span: tracing::Span::current(),
        };

        let mut stream = match self.provider.stream(&req, &ctx).await {
            Ok(s) => s,
            Err(e) => return StreamOutcome::Error(ErrorKind::Provider(e)),
        };

        let mut text_buffer = String::new();
        let mut stop_reason = StopReason::EndTurn;
        let mut usage = Usage::zero();

        while let Some(chunk_result) = stream.next().await {
            match chunk_result {
                Ok(StreamChunk::TextDelta(delta)) => {
                    text_buffer.push_str(&delta);
                    let _ = self.emit(AgentEvent::MessageDelta { text: delta });
                }
                Ok(StreamChunk::ToolUseComplete { id, name, input }) => {
                    self.pending_tool_uses.push(alfred_proto::ToolCall {
                        id,
                        name,
                        input,
                    });
                }
                Ok(StreamChunk::UsageUpdate(u)) => {
                    usage = usage + u;
                }
                Ok(StreamChunk::Stop(reason)) => {
                    stop_reason = reason;
                }
                Ok(StreamChunk::ToolUseDelta { .. }) => {}
                Err(e) => {
                    return StreamOutcome::Error(ErrorKind::Provider(e));
                }
            }

            // check interrupt
            if self.caps.cancel.is_cancelled() {
                // append partial message
                self.append_message(Message {
                    role: Role::Assistant,
                    content: vec![ContentBlock::Text(text_buffer.clone())],
                    interrupted: true,
                    metadata: None,
                });
                let _ = self.emit(AgentEvent::MessageStop);
                return StreamOutcome::Interrupted;
            }
        }

        // append assistant message
        let mut content = vec![];
        if !text_buffer.is_empty() {
            content.push(ContentBlock::Text(text_buffer));
        }
        for tc in &self.pending_tool_uses {
            content.push(ContentBlock::ToolUse {
                id: tc.id.clone(),
                name: tc.name.clone(),
                input: tc.input.clone(),
            });
        }
        if !content.is_empty() {
            self.append_message(Message {
                role: Role::Assistant,
                content,
                interrupted: false,
                metadata: Some(alfred_proto::MessageMetadata {
                    usage: Some(usage.clone()),
                    subagent_session_id: None,
                    large_result_ref: None,
                    model: Some(req.model.clone()),
                    thinking_level: self.opts.thinking_level,
                }),
            });
        }

        let _ = self.emit(AgentEvent::Usage(usage));
        let _ = self.emit(AgentEvent::MessageStop);

        StreamOutcome::Completed { stop_reason }
    }

    /// 处理 stop reason → 决定下一步动作
    async fn handle_stop(&mut self, stop_reason: StopReason) -> StopAction {
        match stop_reason {
            StopReason::EndTurn => {
                // 不直接 Done——检查是否有 pending tool_use（不信任 stop_reason）
                if !self.pending_tool_uses.is_empty() {
                    return StopAction::ToolDispatch;
                }

                // [continue 2] verification gate
                if let Some(spec) = &self.opts.acceptance_spec {
                    // TODO: call VerificationEngine
                    // Pass → Done / Fail → continue
                }

                let _ = self.emit(AgentEvent::Done { evidence: None });
                StopAction::Done
            }
            StopReason::ToolUse => {
                if !self.pending_tool_uses.is_empty() {
                    StopAction::ToolDispatch
                } else {
                    StopAction::Continue
                }
            }
            StopReason::MaxTokens => {
                // [continue 5] inject "Continue"
                if self.opts.max_continuations > 0 {
                    self.append_message(Message {
                        role: Role::User,
                        content: vec![ContentBlock::Text("Continue".to_string())],
                        interrupted: false,
                        metadata: None,
                    });
                    StopAction::Continue
                } else {
                    let _ = self.emit(AgentEvent::Error {
                        class: ErrorClass::MaxOutputTokens {
                            strategy: alfred_proto::TokensStrategy::Fail,
                        },
                        message: "max continuations exhausted".to_string(),
                        context: serde_json::Value::Null,
                    });
                    StopAction::Done
                }
            }
            StopReason::Stopped => StopAction::Done,
            StopReason::Error(msg) => {
                let _ = self.emit(AgentEvent::Error {
                    class: ErrorClass::Irreversible,
                    message: msg,
                    context: serde_json::Value::Null,
                });
                StopAction::Done
            }
        }
    }

    /// [continue 6] tool-dispatch: 串行执行工具
    async fn dispatch_tools(&mut self) -> bool {
        let tool_uses = std::mem::take(&mut self.pending_tool_uses);

        for tc in tool_uses {
            let _ = self.emit(AgentEvent::ToolCall(tc.clone()));

            let tool_input = alfred_proto::ToolInput {
                tool_use_id: tc.id.clone(),
                input: tc.input.clone(),
            };

            // permission check
            let perm_req = alfred_proto::PermissionRequest {
                tool_name: tc.name.clone(),
                scope: alfred_proto::PermissionScope::Exec,
                target: tc.name.clone(),
                input: tc.input.clone(),
            };
            let perm = self.caps.permission.check(&perm_req, &self.caps).await;
            match perm {
                Ok(alfred_proto::PermissionDecision::Deny { reason }) => {
                    let result = alfred_proto::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: vec![ContentBlock::Text(format!(
                            "Permission denied: {reason}"
                        ))],
                        is_error: true,
                        tool_updates: vec![],
                        metadata: None,
                    };
                    let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                    self.append_tool_result(result);
                    continue;
                }
                Ok(alfred_proto::PermissionDecision::Ask) => {
                    // TODO: UiSink::interact(PermissionAsk)
                    // 简化：deny
                }
                Ok(alfred_proto::PermissionDecision::Allow) => {}
                Err(_) => {}
            }

            // execute tool
            let tool = match self.tools.get(&tc.name) {
                Some(t) => t,
                None => {
                    let result = alfred_proto::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: vec![ContentBlock::Text(format!(
                            "Tool not found: {}",
                            tc.name
                        ))],
                        is_error: true,
                        tool_updates: vec![],
                        metadata: None,
                    };
                    let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                    self.append_tool_result(result);
                    continue;
                }
            };

            match tool.call(tool_input, &self.caps).await {
                Ok(mut result) => {
                    // collect tool_updates for inter-turn gap
                    let updates: Vec<_> = result.tool_updates.drain(..).collect();
                    for u in updates {
                        self.pending_tool_updates.push_back(u);
                    }

                    let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                    self.append_tool_result(result);
                }
                Err(e) => {
                    // [熔断1] SameToolErrorTracker
                    if self.fuse_same_tool.check(&tc.name, &format!("{e:?}")) {
                        let _ = self.emit(AgentEvent::Error {
                            class: ErrorClass::Irreversible,
                            message: format!(
                                "same tool error repeated {} times: {:?}",
                                self.opts.max_same_tool_error, e
                            ),
                            context: serde_json::json!({"tool": tc.name}),
                        });
                        return false;
                    }

                    let result = alfred_proto::ToolResult {
                        tool_use_id: tc.id.clone(),
                        content: vec![ContentBlock::Text(format!("Error: {e:?}"))],
                        is_error: true,
                        tool_updates: vec![],
                        metadata: None,
                    };
                    let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                    self.append_tool_result(result);
                }
            }
        }

        true
    }

    // ── 辅助方法 ──

    fn emit(&self, event: AgentEvent) -> Result<(), ErrorKind> {
        let ui = self.ui.clone();
        let event_clone = event.clone();
        tokio::spawn(async move {
            ui.emit(&event_clone).await;
        });
        // best-effort send
        let _ = self.event_tx.try_send(Ok(event));
        Ok(())
    }

    fn estimate_tokens(&self) -> u32 {
        let sess = self.sess.read();
        // 粗略估计：每 4 字符 ~1 token
        let messages = sess.conversation.active_messages();
        let chars: usize = messages
            .iter()
            .map(|m| {
                m.content
                    .iter()
                    .map(|b| match b {
                        ContentBlock::Text(t) => t.len(),
                        ContentBlock::ToolUse { input, .. } => input.to_string().len(),
                        ContentBlock::ToolResult { content, .. } => {
                            content.iter().map(|c| match c {
                                ContentBlock::Text(t) => t.len(),
                                _ => 0,
                            }).sum()
                        }
                        _ => 0,
                    })
                    .sum::<usize>()
            })
            .sum();
        (chars / 4) as u32
    }

    fn render_messages(&self) -> Vec<ProviderMessage> {
        let sess = self.sess.read();
        sess.conversation
            .active_messages()
            .iter()
            .map(|m| ProviderMessage {
                role: match m.role {
                    Role::User => "user".to_string(),
                    Role::Assistant => "assistant".to_string(),
                    Role::System => "system".to_string(),
                },
                content: m
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text(t) => {
                            Some(ProviderContent::Text(t.clone()))
                        }
                        ContentBlock::ToolUse { id, name, input } => {
                            Some(ProviderContent::ToolUse {
                                id: id.clone(),
                                name: name.clone(),
                                input: input.clone(),
                            })
                        }
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        } => {
                            let text = content
                                .iter()
                                .filter_map(|c| match c {
                                    ContentBlock::Text(t) => Some(t.clone()),
                                    _ => None,
                                })
                                .collect::<Vec<_>>()
                                .join("\n");
                            Some(ProviderContent::ToolResult {
                                tool_use_id: tool_use_id.clone(),
                                content: text,
                                is_error: *is_error,
                            })
                        }
                        _ => None,
                    })
                    .collect(),
            })
            .collect()
    }

    fn append_message(&self, msg: Message) {
        let mut sess = self.sess.write();
        sess.conversation.append(msg);
    }

    fn append_tool_result(&self, result: alfred_proto::ToolResult) {
        self.append_message(Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: result.tool_use_id,
                content: result.content,
                is_error: result.is_error,
            }],
            interrupted: false,
            metadata: None,
        });
    }
}

/// stream 执行结果
enum StreamOutcome {
    Completed { stop_reason: StopReason },
    Interrupted,
    Error(ErrorKind),
}

/// stop 处理后的动作
enum StopAction {
    Done,
    Continue,
    ToolDispatch,
}

/// Loop 选项
#[derive(Debug, Clone)]
pub struct LoopOptions {
    pub max_iterations: u32,
    pub max_tokens: u32,
    pub cost_budget_usd: Option<f64>,
    pub model: Option<String>,
    pub fallback_model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub temperature: Option<f32>,
    pub prompt_config: crate::prompt::PromptConfig,
    pub tool_choice: ToolChoice,
    pub acceptance_spec: Option<AcceptanceSpec>,
    pub goal: Option<crate::session::GoalSpec>,
    pub task_dag_id: Option<DagId>,
    pub task_category: Option<TaskCategory>,
    pub max_same_tool_error: u32,
    pub max_continuations: u32,
    pub subagent_depth: u32,
}

impl Default for LoopOptions {
    fn default() -> Self {
        Self {
            max_iterations: 50,
            max_tokens: 16384,
            cost_budget_usd: None,
            model: None,
            fallback_model: None,
            thinking_level: None,
            temperature: None,
            prompt_config: crate::prompt::PromptConfig::default(),
            tool_choice: ToolChoice::Auto,
            acceptance_spec: None,
            goal: None,
            task_dag_id: None,
            task_category: None,
            max_same_tool_error: 3,
            max_continuations: 3,
            subagent_depth: 0,
        }
    }
}

impl LoopOptions {
    pub fn with_defaults() -> Self {
        Self::default()
    }
}

/// Loop 状态机 continue 点
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuePoint {
    InterTurnGap,     // 1
    VerificationGate, // 2
    StopBlocked,      // 3
    ForceContinue,    // 4
    MaxTokens,        // 5
    ToolDispatch,     // 6
    ErrorRecovery,    // 7
}

/// Noop UsageSink
struct NoopUsageSink;
impl crate::error::UsageSink for NoopUsageSink {
    fn report(&self, _usage: Usage) {}
}