//! AgentLoop — 核心驱动器状态机
//!
//! 7 continue 点 + 4 层熔断 + 完成判定门。
//! Done = 证据授权的状态转换（非 agent 自报告）。
//! Loop = 状态机，不信任 stop_reason。

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;

use futures::stream::{Stream, StreamExt};
use parking_lot::RwLock;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use alfred_proto::{
    AcceptanceSpec, AgentEvent, ContentBlock, DagId, ErrorClass, ErrorKind, EventEnvelope,
    Message, ProviderMessage, ProviderRequest, Role, StreamChunk, StopReason, TaskCategory,
    ThinkingLevel, ToolChoice, Usage,
};

use crate::capability::Capabilities;
use crate::fuse::{CostBudgetGuard, MaxIterationsGuard, SameToolErrorTracker, ZeroGainTracker};
use crate::model::{ModelRouter, ResolveOpts};
use crate::prompt::{PromptCtx, PromptRegistry};
use crate::provider::Provider;
use crate::session::Session;
use crate::tool::ToolRegistry;
use crate::hook::{HookOutcome, StopOutcome};
use alfred_proto::ProviderContent;
use crate::ui::UiSink;
use crate::memory as alfred_core_memory;

/// Agent 事件流
pub type AgentStream =
    Pin<Box<dyn Stream<Item = Result<alfred_proto::EventEnvelope, ErrorKind>> + Send>>;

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
        Self::run_with_prompts(sess, provider, tools, caps, ui, router, opts, Arc::new(PromptRegistry::new()))
    }

    /// 带 PromptRegistry 的 run（system_prompt 唯一权威入口）
    #[allow(clippy::too_many_arguments)]
    pub fn run_with_prompts(
        sess: Arc<RwLock<Session>>,
        provider: Arc<dyn Provider>,
        tools: Arc<ToolRegistry>,
        caps: Capabilities,
        ui: Arc<dyn UiSink>,
        router: Arc<ModelRouter>,
        opts: LoopOptions,
        prompts: Arc<PromptRegistry>,
    ) -> AgentStream {
        let (tx, rx) = mpsc::channel::<Result<alfred_proto::EventEnvelope, ErrorKind>>(128);

        let trace_id = uuid::Uuid::new_v4().to_string();
        let engine = LoopEngine {
            sess,
            provider,
            tools,
            caps,
            ui: ui.clone(),
            router,
            opts: opts.clone(),
            event_tx: tx,
            prompts,
            trace_id,
            event_id: std::sync::atomic::AtomicU64::new(0),
            turn_index: std::sync::atomic::AtomicU32::new(0),
            fuse_same_tool: SameToolErrorTracker::new(opts.max_same_tool_error),
            fuse_zero_gain: ZeroGainTracker::new(3),
            fuse_cost: CostBudgetGuard::new(opts.cost_budget_usd.unwrap_or(f64::MAX)),
            fuse_max_iter: MaxIterationsGuard::new(opts.max_iterations),
            pending_tool_updates: VecDeque::new(),
            pending_tool_uses: Vec::new(),
            iteration: 0,
            retry_count: 0,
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
    event_tx: mpsc::Sender<Result<alfred_proto::EventEnvelope, ErrorKind>>,
    /// system prompt 唯一权威来源
    prompts: Arc<PromptRegistry>,
    /// run 级 trace id
    trace_id: String,
    /// 事件 id 生成器
    event_id: std::sync::atomic::AtomicU64,
    /// turn 序号
    turn_index: std::sync::atomic::AtomicU32,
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
    /// 连续错误重试计数（用于错误恢复）
    retry_count: u32,
}

impl LoopEngine {
    async fn run_loop(mut self) {
        tracing::info!(trace_id = %self.trace_id, "agent loop started");
        // 重置 compact 级别到 L2（每次 run 从温和级别开始）
        self.caps.compactor.reset_compact_level();
        let _ = self.emit(AgentEvent::LoopStarted);
        'outer: loop {
            self.iteration += 1;
            let turn = self.turn_index.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let _ = self.emit(AgentEvent::TurnStart { turn_index: turn });

            // ── [continue 1] INTER-TURN GAP ──
            if !self.inter_turn_gap().await {
                tracing::info!(trace_id = %self.trace_id, "inter_turn_gap requested stop");
                let _ = self.emit(AgentEvent::TurnEnd { turn_index: turn });
                break;
            }

            // 熔断检查
            if self.check_fuses().await {
                tracing::warn!(trace_id = %self.trace_id, "fuse triggered, stopping loop");
                let _ = self.emit(AgentEvent::TurnEnd { turn_index: turn });
                break;
            }

            // build_request + provider.stream
            let stream_result = self.build_and_stream().await;

            let stop_action = match stream_result {
                StreamOutcome::Completed { stop_reason } => {
                    // 成功完成 → 重置重试计数
                    self.retry_count = 0;
                    match self.handle_stop(stop_reason).await {
                        StopAction::Done => StopAction::Done,
                        StopAction::Continue => StopAction::Continue,
                        StopAction::ToolDispatch => {
                            // [continue 6] tool-dispatch
                            if !self.dispatch_tools().await {
                                break;
                            }
                            StopAction::Continue
                        }
                    }
                }
                StreamOutcome::Interrupted => {
                    // interrupt → 回到 [continue 1]，重置重试
                    self.retry_count = 0;
                    let text = self.drain_interrupt_text();
                    let _ = self.emit(AgentEvent::InterruptProcessed {
                        text: text.clone(),
                    });
                    tracing::info!(trace_id = %self.trace_id, text = %text, "interrupt processed");
                    StopAction::Continue
                }
                StreamOutcome::Error(e) => {
                    // [continue 7] error-recovery with exponential backoff + fallback
                    self.retry_count += 1;
                    let max_retries = 3u32;

                    // E-04 修复：正确分类错误类型
                    let is_rate_limit = matches!(e, ErrorKind::Provider(alfred_proto::ProviderError::RateLimit { .. }));
                    let is_server_error = matches!(e, ErrorKind::Provider(alfred_proto::ProviderError::ServerError { .. }));
                    let is_network = matches!(e, ErrorKind::Provider(alfred_proto::ProviderError::NetworkFailure(_)) | ErrorKind::Network(_));
                    // 检测上下文溢出：InvalidRequest 中包含 context_length/max_tokens 关键词
                    let is_context_overflow = matches!(
                        e,
                        ErrorKind::Provider(alfred_proto::ProviderError::InvalidRequest(ref msg))
                            if msg.contains("context") || msg.contains("too long") || msg.contains("maximum")
                    );

                    if is_context_overflow && self.retry_count <= max_retries {
                        // 上下文溢出 → 强制 compact 后重试（不退避）
                        tracing::warn!(trace_id = %self.trace_id, retry = self.retry_count, "context overflow detected, forcing compact");
                        let compactor = self.caps.compactor.clone();
                        let mut conv_clone = {
                            let sess_guard = self.sess.read();
                            sess_guard.conversation.clone_fields()
                        };
                        let _ = compactor.compact(&mut conv_clone, &self.caps).await;
                        {
                            let mut sess_guard = self.sess.write();
                            sess_guard.conversation.boundary = conv_clone.boundary;
                        }
                        let _ = self.emit(AgentEvent::ContextCompacted { new_boundary: conv_clone.boundary as u64 });
                        let _ = self.emit(AgentEvent::TurnEnd { turn_index: turn });
                        continue 'outer;
                    }

                    if self.retry_count <= max_retries && (is_rate_limit || is_server_error || is_network) {
                        // 可重试错误 → 指数退避 + jitter（不 compact）
                        let base_ms = 500u64;
                        let backoff_ms = base_ms * 2u64.pow(self.retry_count - 1);
                        let jitter = (uuid::Uuid::new_v4().as_u128() as u64) % 200;
                        let delay = std::time::Duration::from_millis(backoff_ms + jitter);
                        tracing::warn!(
                            trace_id = %self.trace_id,
                            retry = self.retry_count,
                            max = max_retries,
                            delay_ms = delay.as_millis(),
                            error = ?e,
                            "stream error, retrying with backoff"
                        );
                        tokio::time::sleep(delay).await;
                        let _ = self.emit(AgentEvent::TurnEnd { turn_index: turn });
                        continue 'outer;
                    }

                    // 超过重试次数 → 尝试 fallback model
                    if let Some(fallback) = &self.opts.fallback_model {
                        if self.retry_count == max_retries + 1 {
                            tracing::warn!(trace_id = %self.trace_id, fallback = %fallback, "switching to fallback model");
                            self.opts.model = Some(fallback.clone());
                            let _ = self.emit(AgentEvent::TurnEnd { turn_index: turn });
                            continue 'outer;
                        }
                    }

                    // 无法恢复 → 不可逆错误
                    let _ = self.emit(AgentEvent::Error {
                        class: ErrorClass::Irreversible,
                        message: format!("{e:?}"),
                        context: serde_json::json!({"retries": self.retry_count}),
                    });
                    tracing::error!(trace_id = %self.trace_id, error = ?e, retries = self.retry_count, "stream error, exhausted retries");
                    break;
                }
            };

            // Done → 进入 follow_up drain（不再 break，fall-through 到 drain）
            if matches!(stop_action, StopAction::Done) {
                // ── [POST-RUN] FollowUp ──
                // drain follow_up queue：如果有待处理 follow_up，启动新 run
                loop {
                    let follow_up_msg = {
                        let mut sess_guard = self.sess.write();
                        sess_guard.injection.follow_up.try_recv().ok()
                    };
                    match follow_up_msg {
                        Some(text) => {
                            // 追加 user 消息，启动新 run
                            {
                                let mut sess_guard = self.sess.write();
                                sess_guard.conversation.append(Message {
                                    role: Role::User,
                                    content: vec![ContentBlock::Text(text.clone())],
                                    interrupted: false,
                                    metadata: None,
                                });
                                sess_guard.updated_at = chrono::Utc::now();
                            }
                            let _ = self.emit(AgentEvent::FollowUpStarted {
                                text: text.clone(),
                            });
                            tracing::info!(trace_id = %self.trace_id, text = %text, "follow_up started");
                            // 重置 per-run 计数器，进入新 run
                            self.iteration = 0;
                            self.fuse_max_iter.reset();
                            self.fuse_zero_gain.reset();
                            // 继续外层 run loop
                            continue 'outer;
                        }
                        None => {
                            tracing::info!(trace_id = %self.trace_id, "loop done (no follow_up)");
                            break 'outer;
                        }
                    }
                }
            }
        }
        let _ = self.emit(AgentEvent::LoopEnded);
        tracing::info!(trace_id = %self.trace_id, "agent loop exited");
    }

    /// [continue 1] inter-turn gap: drain queues + apply tool_updates + compact check
    async fn inter_turn_gap(&mut self) -> bool {
        // apply pending tool_updates（无并发竞态）
        if !self.pending_tool_updates.is_empty() {
            let updates: Vec<_> = self.pending_tool_updates.drain(..).collect();
            self.tools.apply_updates(updates);
        }

        // drain steer queue：inter-turn 追加需求
        self.drain_steer_queue().await;

        // drain next_turn queue：post-tool 下一轮提示
        self.drain_next_turn_queue().await;

        // compact check
        let budget = alfred_proto::TokenBudget {
            context_window: self.opts.max_tokens,
            max_output_tokens: self.opts.max_tokens,
            effective_limit: self.opts.max_tokens,
            task_budget_remaining: self.opts.max_tokens as i64,
        };
        let compactor = self.caps.compactor.clone();
        let conv_clone = {
            let sess_guard = self.sess.read();
            sess_guard.conversation.clone_fields()
        };
        let should_compact = compactor
            .should_compact(&conv_clone, &budget)
            .await;
        if should_compact {
            // 取出 conversation，compact，写回（避免 RwLockWriteGuard 跨 await）
            let mut conv_clone = {
                let sess_guard = self.sess.read();
                sess_guard.conversation.clone_fields()
            };
            match compactor.compact(&mut conv_clone, &self.caps).await {
                Ok(_usage) => {
                    let new_boundary = conv_clone.boundary as u64;
                    {
                        let mut sess_guard = self.sess.write();
                        sess_guard.conversation.boundary = conv_clone.boundary;
                    }
                    let _ = self.emit(AgentEvent::ContextCompacted {
                        new_boundary,
                    });
                }
                Err(e) => {
                    let _ = self.emit(AgentEvent::Error {
                        class: ErrorClass::Irreversible,
                        message: format!("compact failed: {:?}", e),
                        context: serde_json::Value::Null,
                    });
                    return false;
                }
            }
        }

        true
    }

    /// drain steer 队列：合并所有 pending steer 文本为单条 user 消息
    async fn drain_steer_queue(&mut self) {
        let mut steer_texts: Vec<String> = Vec::new();
        let queue_mode = {
            let sess_guard = self.sess.read();
            sess_guard.injection.mode
        };
        loop {
            let next = {
                let mut sess_guard = self.sess.write();
                sess_guard.injection.steer.try_recv().ok()
            };
            match next {
                Some(req) => {
                    tracing::debug!(trace_id = %self.trace_id, "steer drained");
                    steer_texts.push(req.text);
                    // OneAtATime 模式：只取最新一条 steer，丢弃之前的
                    if matches!(queue_mode, crate::injection::QueueMode::OneAtATime) && steer_texts.len() > 1 {
                        steer_texts = steer_texts.split_off(steer_texts.len() - 1);
                    }
                }
                None => break,
            }
        }
        if !steer_texts.is_empty() {
            let merged = steer_texts.join("\n");
            {
                let mut sess_guard = self.sess.write();
                sess_guard.conversation.append(Message {
                    role: Role::User,
                    content: vec![ContentBlock::Text(merged.clone())],
                    interrupted: false,
                    metadata: None,
                });
                sess_guard.updated_at = chrono::Utc::now();
            }
            let _ = self.emit(AgentEvent::SteerInjected { text: merged });
        }
    }

    /// drain next_turn 队列：合并所有 pending next_turn 提示为单条 user 消息
    async fn drain_next_turn_queue(&mut self) {
        let mut next_turn_texts: Vec<String> = Vec::new();
        loop {
            let next = {
                let mut sess_guard = self.sess.write();
                sess_guard.injection.next_turn.try_recv().ok()
            };
            match next {
                Some(text) => {
                    tracing::debug!(trace_id = %self.trace_id, "next_turn drained");
                    next_turn_texts.push(text);
                }
                None => break,
            }
        }
        if !next_turn_texts.is_empty() {
            let merged = next_turn_texts.join("\n");
            let mut sess_guard = self.sess.write();
            sess_guard.conversation.append(Message {
                role: Role::User,
                content: vec![ContentBlock::Text(merged)],
                interrupted: false,
                metadata: None,
            });
            sess_guard.updated_at = chrono::Utc::now();
        }
    }

    /// 中断时提取已 yield 的 assistant 文本作为 interrupt context
    fn drain_interrupt_text(&self) -> String {
        // 取最近一条 assistant 消息的 text（interrupt 路径已 append partial）
        let sess_guard = self.sess.read();
        let text = sess_guard
            .conversation
            .messages
            .last()
            .map(|m| {
                m.content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default();
        // §19.5: interrupt 后追加 user 消息标记中断点
        // （read guard 释放后 append）
        drop(sess_guard);
        if !text.is_empty() {
            self.append_message(Message {
                role: Role::User,
                content: vec![ContentBlock::Text(format!(
                    "[interrupt: assistant was stopped after yielding {} chars]",
                    text.len()
                ))],
                interrupted: true,
                metadata: None,
            });
        }
        text
    }

    /// 检查 4 层熔断
    async fn check_fuses(&mut self) -> bool {
        if self.fuse_max_iter.increment_and_check() {
            self.trace_event("FuseTriggered", crate::trace::EventSource::AgentLoop,
                serde_json::json!({"fuse": "max_iter", "iteration": self.iteration, "max": self.opts.max_iterations}));
            let _ = self.emit(AgentEvent::Error {
                class: ErrorClass::Irreversible,
                message: format!("max iterations ({}) exceeded", self.opts.max_iterations),
                context: serde_json::json!({"iteration": self.iteration}),
            });
            return true;
        }
        // cost budget 检查（累积值由 report() 维护）
        if self.opts.cost_budget_usd.is_some()
            && self.fuse_cost.accumulated_usd() >= self.opts.cost_budget_usd.unwrap_or(f64::MAX)
        {
            let _ = self.emit(AgentEvent::Error {
                class: ErrorClass::Irreversible,
                message: format!(
                    "cost budget ${:.4} exceeded (spent ${:.4})",
                    self.opts.cost_budget_usd.unwrap_or(f64::MAX),
                    self.fuse_cost.accumulated_usd()
                ),
                context: serde_json::json!({"spent_usd": self.fuse_cost.accumulated_usd()}),
            });
            return true;
        }
        // zero-gain 检查在 dispatch_tools 中按工具结果 hash 进行（此处无工具结果上下文）
        false
    }

    /// build_request + provider.stream → 收集 stream chunks
    async fn build_and_stream(&mut self) -> StreamOutcome {
        // 提取最后一条 user 消息文本
        {
            let sess = self.sess.read();
            if let Some(last) = sess.conversation.messages.last() {
                if matches!(last.role, Role::User) {
                    let text: String = last.content.iter().filter_map(|c| match c {
                        ContentBlock::Text(t) => Some(t.as_str()),
                        _ => None,
                    }).collect::<Vec<_>>().join(" ");
                    if !text.is_empty() {
                        let _ = self.emit(AgentEvent::UserMessageReceived { text });
                    }
                }
            }
        }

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

        // 2. memory context injection: load_project_memory → kg_scoped_recall → task_frontier
        let mut system_prompt = self.build_system_prompt().await;

        // E-03 修复：Plan 模式——过滤工具集 + 注入 plan-mode 系统提示
        let session_mode = self.caps.session.mode();
        let is_plan_mode = matches!(session_mode, alfred_proto::SessionMode::Plan { .. });

        // 3. build ProviderRequest
        let messages = self.render_messages();
        // Plan 模式下只提供只读工具（Read/Glob/Grep/Task）
        let tool_defs = if is_plan_mode {
            let all_tools = self.tools.list();
            let plan_allowed = ["Read", "Glob", "Grep", "Task"];
            all_tools.into_iter()
                .filter(|t| plan_allowed.contains(&t.name.as_str()))
                .collect::<Vec<_>>()
        } else {
            self.tools.list()
        };

        if is_plan_mode {
            system_prompt.push_str("\n\n## PLAN MODE\nYou are in plan mode. Do NOT make any changes to files. Use only read-only tools to investigate and produce a plan. When ready, use the PlanGate tool to exit plan mode and submit your plan.\n");
        }
        // cache_control: 在 system_prompt 末尾 + 最后一条 user 消息处设置断点
        // 借鉴 cc 的 cache_control: {type: "ephemeral"} 策略
        let cache_control = {
            let msg_count = messages.len();
            let mut breakpoints = vec![alfred_proto::CacheBreakpoint {
                message_index: 0, // system prompt
                block_index: None,
            }];
            if msg_count > 0 {
                breakpoints.push(alfred_proto::CacheBreakpoint {
                    message_index: msg_count - 1, // 最新消息
                    block_index: None,
                });
            }
            breakpoints
        };
        let req = ProviderRequest {
            model: resolved.model_id,
            messages,
            tools: tool_defs,
            system_prompt,
            max_tokens: resolved.max_tokens,
            temperature: self.opts.temperature,
            tool_choice: self.opts.tool_choice.clone(),
            cache_control,
            credential: self.opts.credential.clone(),
            thinking: resolved.thinking,
        };

        // 4. emit MessageStart
        let _ = self.emit(AgentEvent::MessageStart {
            role: Role::Assistant,
        });

        // 5. provider.stream
        let ctx = crate::provider::ProviderCtx {
            cancel: self.caps.cancel.clone(),
            usage_sink: Arc::new(crate::error::AccumulatingUsageSink::new()),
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

        let _ = self.emit(AgentEvent::Usage(usage.clone()));
        // cost budget fuse: report usage
        if self.fuse_cost.report(&usage) {
            tracing::warn!(
                trace_id = %self.trace_id,
                spent = self.fuse_cost.accumulated_usd(),
                "cost budget fuse triggered"
            );
        }
        let _ = self.emit(AgentEvent::MessageStop);

        StreamOutcome::Completed { stop_reason }
    }

    /// 处理 stop reason → 决定下一步动作
    async fn handle_stop(&mut self, stop_reason: StopReason) -> StopAction {
        // on_stop hook（best-effort，不阻塞状态机）
        let hooks = self.caps.hooks.hooks();
        for hook in &hooks {
            match hook.on_stop(&stop_reason, &self.caps).await {
                Ok(StopOutcome::Block(reason)) => {
                    let _ = self.emit(AgentEvent::Error {
                        class: ErrorClass::Irreversible,
                        message: format!("stopped by hook: {reason}"),
                        context: serde_json::json!({"stop_reason": format!("{:?}", stop_reason)}),
                    });
                    return StopAction::Done;
                }
                Ok(StopOutcome::ForceContinue) => {
                    return StopAction::Continue;
                }
                Ok(StopOutcome::Allow) => {}
                Err(_) => {}
            }
        }
        self.trace_event("HookOnStop", crate::trace::EventSource::AgentLoop,
            serde_json::json!({"stop_reason": format!("{:?}", stop_reason)}));

        // Memory extraction: 在每次 stop 时提取关键记忆（best-effort，不阻塞状态机）
        // 借鉴 ARCHITECTURE.md §10.2 MemoryExtractor——每轮 on_stop hook 提取
        // 关键决策、pattern、pitfall、API 用法 → store_auto + kg_upsert
        if matches!(stop_reason, StopReason::EndTurn) {
            let messages = self.caps.session.active_messages().await.unwrap_or_default();
            if !messages.is_empty() {
                let scope = alfred_proto::RecallScope {
                    min_score: 0.0,
                    decay_factor: 1.0,
                    max_results: 10,
                    max_level: None,
                };
                let caps_clone = self.caps.clone_for_spawn();
                tokio::spawn(async move {
                    match caps_clone.memory.distill(&messages, &scope).await {
                        Ok(ids) => {
                            if !ids.is_empty() {
                                tracing::debug!(count = ids.len(), "memory distill extracted entries");
                            }
                        }
                        Err(e) => {
                            tracing::warn!(error = ?e, "memory distill failed");
                        }
                    }
                });
            }
        }

        match stop_reason {
            StopReason::EndTurn => {
                // 不直接 Done——检查是否有 pending tool_use（不信任 stop_reason）
                if !self.pending_tool_uses.is_empty() {
                    return StopAction::ToolDispatch;
                }

                // [continue 2] verification gate
                if let Some(spec) = &self.opts.acceptance_spec {
                    // 调用 VerificationEngine
                    let result = self.caps.verification.verify(spec, &self.caps).await;
                    self.trace_event("VerificationGate", crate::trace::EventSource::AgentLoop,
                        serde_json::json!({"has_spec": true, "result_type": match &result { Ok(r) => format!("{:?}", r), Err(_) => "error".to_string() }}));
                    match result {
                        Ok(alfred_proto::VerificationResult::Pass { evidence }) => {
                            let _ = self.emit(AgentEvent::Done { evidence: Some(evidence) });
                            return StopAction::Done;
                        }
                        Ok(alfred_proto::VerificationResult::Fail { reason, .. }) => {
                            let _ = self.emit(AgentEvent::Error {
                                class: ErrorClass::NeedsUserIntervention,
                                message: format!("verification failed: {}", reason),
                                context: serde_json::json!({"reason": reason}),
                            });
                            // 继续循环让 agent 修复
                            return StopAction::Continue;
                        }
                        Ok(alfred_proto::VerificationResult::Inconclusive) => {
                            // inconclusive → 通过 UiSink 询问用户
                            let ui_req = alfred_proto::UiRequest::VerificationPrompt(
                                alfred_proto::VerificationPromptRequest {
                                    spec_summary: format!("{:?}", spec),
                                    evidence: vec![],
                                    inconclusive_count: 1,
                                    options: vec![alfred_proto::VerificationOption {
                                        label: "Accept".to_string(),
                                        action: alfred_proto::VerificationAction::Accept,
                                    }],
                                },
                            );
                            let resp = self.ui.interact(&ui_req).await;
                            match resp {
                                alfred_proto::UiResponse::Verification(resp) => {
                                    match resp.action {
                                        alfred_proto::VerificationAction::Accept => {
                                            let _ = self.emit(AgentEvent::Done { evidence: None });
                                            return StopAction::Done;
                                        }
                                        _ => return StopAction::Continue,
                                    }
                                }
                                _ => return StopAction::Continue,
                            }
                        }
                        Err(e) => {
                            let _ = self.emit(AgentEvent::Error {
                                class: ErrorClass::NeedsUserIntervention,
                                message: format!("verification error: {:?}", e),
                                context: serde_json::Value::Null,
                            });
                            return StopAction::Continue;
                        }
                    }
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

    /// [continue 6] tool-dispatch: 根据 is_concurrency_safe 动态规划串行/并行
    async fn dispatch_tools(&mut self) -> bool {
        let tool_uses = std::mem::take(&mut self.pending_tool_uses);
        self.trace_event("ToolDispatched", crate::trace::EventSource::AgentLoop,
            serde_json::json!({"count": tool_uses.len(), "tools": tool_uses.iter().map(|t| &t.name).collect::<Vec<_>>()}));

        // 分区：concurrency_safe 工具可并行，非安全工具串行
        // 但权限检查必须串行（避免并发权限竞态）
        // 策略：先串行做权限检查，再并行执行 safe 工具，串行执行 unsafe 工具

        // Phase 1: 串行权限检查
        let mut approved: Vec<(alfred_proto::ToolCall, alfred_proto::ToolInput, Arc<dyn crate::tool::Tool>)> = Vec::new();
        for tc in tool_uses {
            let _ = self.emit(AgentEvent::ToolCall(tc.clone()));

            let tool_input = alfred_proto::ToolInput {
                tool_use_id: tc.id.clone(),
                input: tc.input.clone(),
            };

            // 查找工具实例以获取属性（is_read_only 等）
            let tool_instance = self.tools.get(&tc.name);
            let is_read_only = tool_instance.as_ref().map(|t| t.is_read_only()).unwrap_or(false);

            // E-01 修复：按工具类型动态映射 PermissionScope
            // E-02 修复：按 is_read_only + scope 动态映射 RiskLevel
            let (scope, risk_level) = infer_permission(&tc.name, is_read_only, &tc.input);

            // target：优先从 input 提取实际操作对象（路径/URL/命令），回退到工具名
            let target = extract_permission_target(&tc.name, &tc.input);

            // permission check
            let perm_req = alfred_proto::PermissionRequest {
                tool_name: tc.name.clone(),
                scope,
                target: target.clone(),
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
                    // 通过 UiSink::interact(PermissionAsk) 询问用户
                    let ui_req = alfred_proto::UiRequest::PermissionAsk(
                        alfred_proto::PermissionAskRequest {
                            tool_name: tc.name.clone(),
                            scope,
                            target: target.clone(),
                            input: tc.input.clone(),
                            risk_level,
                            options: vec![],
                        },
                    );
                    let resp = self.ui.interact(&ui_req).await;
                    match resp {
                        alfred_proto::UiResponse::Permission(perm_resp) => {
                            match perm_resp.action {
                                alfred_proto::PermissionAction::AllowOnce
                                | alfred_proto::PermissionAction::AlwaysAllow { .. } => {}
                                alfred_proto::PermissionAction::DenyOnce
                                | alfred_proto::PermissionAction::AlwaysDeny { .. } => {
                                    let result = alfred_proto::ToolResult {
                                        tool_use_id: tc.id.clone(),
                                        content: vec![ContentBlock::Text(
                                            "permission denied by user".to_string(),
                                        )],
                                        is_error: true,
                                        tool_updates: vec![],
                                        metadata: None,
                                    };
                                    let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                                    self.append_tool_result(result);
                                    continue;
                                }
                            }
                        }
                        alfred_proto::UiResponse::Cancelled { .. } => {
                            // 超时/取消 → deny
                            let result = alfred_proto::ToolResult {
                                tool_use_id: tc.id.clone(),
                                content: vec![ContentBlock::Text(
                                    "permission denied (timeout/cancelled)".to_string(),
                                )],
                                is_error: true,
                                tool_updates: vec![],
                                metadata: None,
                            };
                            let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                            self.append_tool_result(result);
                            continue;
                        }
                        _ => {}
                    }
                }
                Ok(alfred_proto::PermissionDecision::Allow) => {}
                Err(_) => {}
            }

            // 获取 tool 实例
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

            approved.push((tc, tool_input, tool));
        }

        // Phase 2: 分区执行
        let mut safe_futures: Vec<tokio::task::JoinHandle<(String, Result<alfred_proto::ToolResult, alfred_proto::ToolError>)>> = Vec::new();
        let mut unsafe_calls: Vec<(String, alfred_proto::ToolInput, Arc<dyn crate::tool::Tool>, alfred_proto::ToolCall)> = Vec::new();

        for (tc, input, tool) in approved {
            if tool.is_concurrency_safe() {
                // safe → 并行（Capabilities 字段都是 Arc，可以共享）
                let tool_clone = tool.clone();
                let fs = self.caps.fs.clone();
                let shell = self.caps.shell.clone();
                let exec_env = self.caps.exec_env.clone();
                let session = self.caps.session.clone();
                let permission = self.caps.permission.clone();
                let sandbox = self.caps.sandbox.clone();
                let memory = self.caps.memory.clone();
                let perception = self.caps.perception.clone();
                let verification = self.caps.verification.clone();
                let mcp = self.caps.mcp.clone();
                let hooks = self.caps.hooks.clone();
                let compactor = self.caps.compactor.clone();
                let config = self.caps.config.clone();
                let cancel = self.caps.cancel.clone();
                let event_sink = self.caps.event_sink.clone();
                let ui_sink = self.caps.ui_sink.clone();
                let caps = Capabilities {
                    fs, shell, exec_env, session, permission, sandbox,
                    memory, perception, verification, mcp, hooks, compactor, config, cancel, event_sink, ui_sink,
                    provider: None,
                };
                let id = tc.id.clone();
                let tc_for_hook = tc.clone();
                let hooks = self.caps.hooks.clone();
                safe_futures.push(tokio::spawn(async move {
                    // before_tool_call hook (in spawn context)
                    let mut tc_mut = tc_for_hook.clone();
                    for hook in hooks.hooks() {
                        let _ = hook.before_tool_call(&mut tc_mut, &caps).await;
                    }
                    let result = tool_clone.call(input, &caps).await;
                    // after_tool_call hook (in spawn context)
                    if let Ok(mut res) = result {
                        for hook in hooks.hooks() {
                            let _ = hook.after_tool_call(&tc_for_hook, &mut res, &caps).await;
                        }
                        (id, Ok(res))
                    } else {
                        (id, result)
                    }
                }));
            } else {
                // unsafe → 串行
                unsafe_calls.push((tc.id.clone(), input, tool, tc));
            }
        }

        // Phase 2a: 串行执行 unsafe 工具
        for (id, input, tool, tc) in unsafe_calls {
            let _ = self.emit(AgentEvent::ToolCallStart { tool_name: tc.name.clone(), tool_use_id: id.clone() });
            // before_tool_call hook
            let mut tc_mut = tc.clone();
            for hook in self.caps.hooks.hooks() {
                match hook.before_tool_call(&mut tc_mut, &self.caps).await {
                    Ok(HookOutcome::Cancel) | Ok(HookOutcome::Skip) => {
                        let result = alfred_proto::ToolResult {
                            tool_use_id: id.clone(),
                            content: vec![ContentBlock::Text("tool call cancelled by hook".to_string())],
                            is_error: true,
                            tool_updates: vec![],
                            metadata: None,
                        };
                        let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                        self.append_tool_result(result);
                        continue;
                    }
                    Ok(HookOutcome::Continue) | Ok(HookOutcome::Replace(_)) => {}
                    Err(_) => {}
                }
            }
            // 记录 hook trace
            self.trace_event("HookBeforeToolCall", crate::trace::EventSource::AgentLoop,
                serde_json::json!({"tool": tc.name, "tool_use_id": id}));

            match tool.call(input, &self.caps).await {
                Ok(mut result) => {
                    // after_tool_call hook
                    for hook in self.caps.hooks.hooks() {
                        let _ = hook.after_tool_call(&tc, &mut result, &self.caps).await;
                    }
                    self.trace_event("HookAfterToolCall", crate::trace::EventSource::AgentLoop,
                        serde_json::json!({"tool": tc.name, "tool_use_id": id, "is_error": result.is_error}));

                    let updates: Vec<_> = result.tool_updates.drain(..).collect();
                    for u in updates {
                        self.pending_tool_updates.push_back(u);
                    }
                    // zero-gain 检查：用工具结果内容 hash（不含 tool_use_id）
                    let result_hash = self.hash_tool_result(&result);
                    if self.fuse_zero_gain.check(&result_hash) {
                        self.trace_event("FuseTriggered", crate::trace::EventSource::AgentLoop,
                            serde_json::json!({"fuse": "zero_gain", "tool": tc.name}));
                        let _ = self.emit(AgentEvent::Error {
                            class: ErrorClass::Irreversible,
                            message: format!("zero information gain: same tool result repeated 3 times from tool '{}'", tc.name),
                            context: serde_json::json!({"fuse": "zero_gain", "tool": tc.name}),
                        });
                        let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                        self.append_tool_result(result);
                        return false;
                    }
                    let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                    self.append_tool_result(result);
                }
                Err(e) => {
                    if self.fuse_same_tool.check(&tool.def().name, &format!("{e:?}")) {
                        let _ = self.emit(AgentEvent::Error {
                            class: ErrorClass::Irreversible,
                            message: format!(
                                "same tool error repeated {} times: {:?}",
                                self.opts.max_same_tool_error, e
                            ),
                            context: serde_json::json!({"tool": tool.def().name}),
                        });
                        let _ = self.emit(AgentEvent::ToolCallEnd { tool_use_id: id, success: false });
                        return false;
                    }
                    let result = alfred_proto::ToolResult {
                        tool_use_id: id,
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

        // Phase 2b: 等待并行 safe 工具
        for handle in safe_futures {
            match handle.await {
                Ok((id, Ok(mut result))) => {
                    let updates: Vec<_> = result.tool_updates.drain(..).collect();
                    for u in updates {
                        self.pending_tool_updates.push_back(u);
                    }
                    // zero-gain 检查（并行路径）
                    let result_hash = self.hash_tool_result(&result);
                    if self.fuse_zero_gain.check(&result_hash) {
                        self.trace_event("FuseTriggered", crate::trace::EventSource::AgentLoop,
                            serde_json::json!({"fuse": "zero_gain", "tool_use_id": id}));
                        let _ = self.emit(AgentEvent::Error {
                            class: ErrorClass::Irreversible,
                            message: "zero information gain: same tool result repeated 3 times".to_string(),
                            context: serde_json::json!({"fuse": "zero_gain"}),
                        });
                        let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                        self.append_tool_result(result);
                        return false;
                    }
                    let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                    self.append_tool_result(result);
                }
                Ok((id, Err(e))) => {
                    let result = alfred_proto::ToolResult {
                        tool_use_id: id,
                        content: vec![ContentBlock::Text(format!("Error: {e:?}"))],
                        is_error: true,
                        tool_updates: vec![],
                        metadata: None,
                    };
                    let _ = self.emit(AgentEvent::ToolResult(result.clone()));
                    self.append_tool_result(result);
                }
                Err(e) => {
                    let _ = self.emit(AgentEvent::Error {
                        class: ErrorClass::Irreversible,
                        message: format!("tool task panicked: {e}"),
                        context: serde_json::Value::Null,
                    });
                }
            }
        }

        // 统一 emit ToolCallEnd（所有工具执行完毕）
        let _ = self.emit(AgentEvent::ToolCallEnd { tool_use_id: String::new(), success: true });

        true
    }

    // ── 辅助方法 ──

    /// 构建完整 system prompt：memory context + PromptRegistry::render
    /// 设计 §7.2：load_project_memory → kg_scoped_recall → task_frontier → build system_prompt
    async fn build_system_prompt(&mut self) -> String {
        let cwd = self.caps.exec_env.cwd().to_path_buf();
        let memory = self.caps.memory.clone();

        // 1. load_project_memory
        let project_memory = match memory.load_project_memory(&cwd).await {
            Ok(pm) => pm,
            Err(e) => {
                tracing::warn!(trace_id = %self.trace_id, error = ?e, "load_project_memory failed");
                alfred_core_memory::ProjectMemory {
                    sections: vec![],
                    source_path: std::path::PathBuf::new(),
                }
            }
        };

        // 2. kg_scoped_recall（基于最近 user 消息）
        let query = {
            let sess_guard = self.sess.read();
            sess_guard
                .conversation
                .active_messages()
                .iter()
                .rev()
                .find(|m| matches!(m.role, Role::User))
                .map(|m| {
                    m.content
                        .iter()
                        .filter_map(|b| match b {
                            ContentBlock::Text(t) => Some(t.as_str()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default()
        };
        let scope = alfred_proto::RecallScope {
            min_score: 0.0,
            decay_factor: 1.0,
            max_results: 10,
            max_level: None,
        };
        let recalled = match memory.kg_scoped_recall(&query, &scope).await {
            Ok(entries) => entries,
            Err(e) => {
                tracing::warn!(trace_id = %self.trace_id, error = ?e, "kg_scoped_recall failed");
                vec![]
            }
        };

        // 3. task_frontier（如有 DAG）
        let task_entries: Vec<String> = if let Some(dag_id) = &self.opts.task_dag_id {
            match memory.task_frontier(dag_id).await {
                Ok(tasks) => tasks
                    .iter()
                    .map(|t| format!("- task {} (step {}): {:?}", t.id.as_str(), t.step_index, t.status))
                    .collect(),
                Err(e) => {
                    tracing::warn!(trace_id = %self.trace_id, error = ?e, "task_frontier failed");
                    vec![]
                }
            }
        } else {
            vec![]
        };

        // 4. emit MemoryRecall 事件
        if !recalled.is_empty() {
            let _ = self.emit(AgentEvent::MemoryRecall {
                entries: recalled.clone(),
            });
        }

        // 5. 拼装 memory context section
        let mut memory_ctx = String::new();
        if !project_memory.sections.is_empty() {
            memory_ctx.push_str("# Project Memory\n");
            for section in &project_memory.sections {
                memory_ctx.push_str(&format!("## {}\n{}\n", section.heading, section.content));
            }
        }
        if !recalled.is_empty() {
            memory_ctx.push_str("# Relevant Memories\n");
            for entry in &recalled {
                memory_ctx.push_str(&format!(
                    "- {:.3}: {}\n",
                    entry.score, entry.entity.content
                ));
            }
        }
        if !task_entries.is_empty() {
            memory_ctx.push_str("# Task Frontier\n");
            for t in &task_entries {
                memory_ctx.push_str(t);
                memory_ctx.push('\n');
            }
        }

        // 6. PromptRegistry::render（注入 memory_ctx 作为 dynamic section override）
        let sess_guard = self.sess.read();
        let prompt_ctx = PromptCtx {
            session: &sess_guard,
            caps: &self.caps,
            opts: &self.opts,
        };
        let mut config = self.opts.prompt_config.clone();
        if !memory_ctx.is_empty() {
            config
                .section_overrides
                .insert("memory_context".to_string(), memory_ctx);
        }
        let rendered = self.prompts.render(&prompt_ctx, &config);
        rendered
    }

    fn emit(&self, event: AgentEvent) -> Result<(), ErrorKind> {
        let id = self
            .event_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let turn = self
            .turn_index
            .load(std::sync::atomic::Ordering::Relaxed);
        let event_type = event.type_name();
        let envelope = EventEnvelope::new(event.clone(), id, turn, self.trace_id.clone());

        // 写入 EventSink（全链路日志——每个 AgentEvent 都对应一条 TraceEvent）
        let trace = crate::trace::TraceEvent {
            trace_id: self.trace_id.clone(),
            span_id: self.trace_id.clone(),
            parent_span_id: None,
            source: crate::trace::EventSource::AgentLoop.as_str().to_string(),
            crate_name: "alfred-core".to_string(),
            event_type: event_type.to_string(),
            payload: serde_json::to_value(&event).unwrap_or_default(),
            seq: id,
        };
        self.caps.event_sink.append(trace);

        // 调用 on_event hooks（best-effort，不阻塞事件流）
        let hooks = self.caps.hooks.hooks();
        let caps_clone = self.caps.clone_for_spawn();
        let event_for_hook = event.clone();
        tokio::spawn(async move {
            for hook in &hooks {
                let _ = hook.on_event(&event_for_hook, &caps_clone).await;
            }
        });

        let ui = self.ui.clone();
        let payload = envelope.payload.clone();
        tokio::spawn(async move {
            ui.emit(&payload).await;
        });
        // 发送完整 EventEnvelope（含 trace_id/timestamp/turn_index/id）
        let _ = self.event_tx.try_send(Ok(envelope));
        Ok(())
    }

    /// 追加事件到 EventSink（可观测/可重放）
    fn trace_event(&self, event_type: &str, source: crate::trace::EventSource, payload: serde_json::Value) {
        let seq = self.event_id.load(std::sync::atomic::Ordering::Relaxed) as u64;
        let event = crate::trace::TraceEvent {
            trace_id: self.trace_id.clone(),
            span_id: self.trace_id.clone(),
            parent_span_id: None,
            source: source.as_str().to_string(),
            crate_name: "alfred-core".to_string(),
            event_type: event_type.to_string(),
            payload,
            seq,
        };
        self.caps.event_sink.append(event);
    }

    /// 计算工具结果内容 hash（不含 tool_use_id，用于 zero-gain 检测）
    fn hash_tool_result(&self, result: &alfred_proto::ToolResult) -> String {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        result.is_error.hash(&mut hasher);
        for block in &result.content {
            if let ContentBlock::Text(t) = block {
                t.hash(&mut hasher);
            }
        }
        format!("{:x}", hasher.finish())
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
        // 工具结果大小预算（ARCHITECTURE.md §11.3 MAX_TOOL_RESULT_BYTES）
        // 超限时截断为 head/tail 预览
        const MAX_RESULT_BYTES: usize = 65_536; // 64KB
        const HEAD_TAIL_CHARS: usize = 2000;

        let mut content = result.content;
        let total_bytes: usize = content
            .iter()
            .map(|c| match c {
                ContentBlock::Text(t) => t.len(),
                _ => 0,
            })
            .sum();

        if total_bytes > MAX_RESULT_BYTES {
            // 截断大型 ToolResult 为 head/tail 预览
            for block in content.iter_mut() {
                if let ContentBlock::Text(text) = block {
                    if text.chars().count() > HEAD_TAIL_CHARS * 2 {
                        let head: String = text.chars().take(HEAD_TAIL_CHARS).collect();
                        let tail: String = text.chars().rev().take(HEAD_TAIL_CHARS).collect::<String>().chars().rev().collect();
                        *text = format!(
                            "{head}\n\n... [{total_bytes} bytes, truncated to {HEAD_TAIL_CHARS}+{HEAD_TAIL_CHARS} preview] ...\n\n{tail}"
                        );
                    }
                }
            }
            tracing::debug!(
                original_bytes = total_bytes,
                max_bytes = MAX_RESULT_BYTES,
                "tool result truncated to fit budget"
            );
        }

        self.append_message(Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: result.tool_use_id,
                content,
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
    /// LLM 凭证（per-run，注入到 ProviderRequest）
    pub credential: alfred_proto::Credential,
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
            credential: alfred_proto::Credential::None,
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

// ── 权限推断辅助函数（E-01/E-02 修复）──

/// 按工具名+属性推断 PermissionScope 和 RiskLevel
fn infer_permission(
    tool_name: &str,
    is_read_only: bool,
    _input: &serde_json::Value,
) -> (alfred_proto::PermissionScope, alfred_proto::RiskLevel) {
    use alfred_proto::{PermissionScope, RiskLevel};

    match tool_name {
        // 只读工具
        "Read" | "Glob" | "Grep" => (PermissionScope::Read, RiskLevel::Safe),
        // 写工具
        "Write" | "Edit" => (PermissionScope::Write, RiskLevel::High),
        // 命令执行
        "Bash" => (PermissionScope::Exec, RiskLevel::Critical),
        // 网络工具
        "WebSearch" | "WebFetch" => (PermissionScope::Net, RiskLevel::Low),
        // MCP/Skill 工具
        "Skill" | "Agent" | "Task" => (PermissionScope::Mcp, RiskLevel::Medium),
        // 记忆/验证/问答
        "MemoryStore" | "Verify" | "AskUser" | "PlanGate" => {
            if is_read_only {
                (PermissionScope::Read, RiskLevel::Safe)
            } else {
                (PermissionScope::Write, RiskLevel::Medium)
            }
        }
        // 未知工具——保守处理
        _ => {
            if is_read_only {
                (PermissionScope::Read, RiskLevel::Low)
            } else {
                (PermissionScope::Exec, RiskLevel::High)
            }
        }
    }
}

/// 从工具输入中提取权限校验的 target（实际操作对象）
fn extract_permission_target(tool_name: &str, input: &serde_json::Value) -> String {
    match tool_name {
        "Read" | "Write" | "Edit" | "Glob" | "Grep" => {
            input.get("file_path")
                .or_else(|| input.get("path"))
                .or_else(|| input.get("pattern"))
                .and_then(|v| v.as_str())
                .unwrap_or(tool_name)
                .to_string()
        }
        "Bash" => {
            input.get("command")
                .and_then(|v| v.as_str())
                .unwrap_or(tool_name)
                .to_string()
        }
        "WebFetch" | "WebSearch" => {
            input.get("url")
                .or_else(|| input.get("query"))
                .and_then(|v| v.as_str())
                .unwrap_or(tool_name)
                .to_string()
        }
        "MemoryStore" => {
            input.get("key")
                .and_then(|v| v.as_str())
                .unwrap_or(tool_name)
                .to_string()
        }
        _ => tool_name.to_string(),
    }
}