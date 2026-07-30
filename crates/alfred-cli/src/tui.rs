//! TUI 模式 — 基于 ratatui + crossterm 的交互式终端界面
//!
//! 无参数启动 `alfred` 时进入 TUI 交互模式。
//! 有参数（-p / run / serve 等）时走对应的子命令。

use std::io::Stdout;
use std::sync::Arc;

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
    Terminal,
};

use alfred_core::{AgentLoop, PromptRegistry};

/// TUI 应用状态
pub struct TuiApp {
    pub messages: Vec<ChatMessage>,
    pub input: String,
    pub cursor_pos: usize,
    pub is_streaming: bool,
    pub streaming_buffer: String,
    pub should_quit: bool,
    pub model_name: String,
    pub tool_count: usize,
    pub status_text: String,
}

#[derive(Clone)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
}

#[derive(Clone, PartialEq)]
pub enum MessageRole {
    User,
    Assistant,
    System,
    Error,
}

impl TuiApp {
    pub fn new(model_name: &str, tool_count: usize) -> Self {
        Self {
            messages: Vec::new(),
            input: String::new(),
            cursor_pos: 0,
            is_streaming: false,
            streaming_buffer: String::new(),
            should_quit: false,
            model_name: model_name.to_string(),
            tool_count,
            status_text: "idle".to_string(),
        }
    }

    pub fn add_message(&mut self, role: MessageRole, content: &str) {
        self.messages.push(ChatMessage { role, content: content.to_string() });
    }

    pub fn append_to_streaming(&mut self, text: &str) {
        self.streaming_buffer.push_str(text);
    }

    pub fn finish_streaming(&mut self) {
        if !self.streaming_buffer.is_empty() {
            self.add_message(MessageRole::Assistant, &self.streaming_buffer.clone());
            self.streaming_buffer.clear();
        }
        self.is_streaming = false;
        self.status_text = "idle".to_string();
    }

    pub fn start_streaming(&mut self) {
        self.is_streaming = true;
        self.streaming_buffer.clear();
        self.status_text = "thinking...".to_string();
    }

    fn messages_to_lines(&self) -> Vec<Line<'_>> {
        let mut lines = Vec::new();

        for msg in &self.messages {
            let (prefix, color) = match msg.role {
                MessageRole::User => ("You", Color::Green),
                MessageRole::Assistant => ("alfred", Color::Cyan),
                MessageRole::System => ("System", Color::Yellow),
                MessageRole::Error => ("Error", Color::Red),
            };
            lines.push(Line::from(vec![Span::styled(
                format!(" {} ", prefix),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )]));
            for content_line in msg.content.lines() {
                lines.push(Line::from(format!("  {}", content_line)));
            }
            lines.push(Line::from(""));
        }

        if self.is_streaming {
            lines.push(Line::from(vec![Span::styled(
                " alfred ",
                Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            )]));
            if self.streaming_buffer.is_empty() {
                lines.push(Line::from("  (thinking...)"));
            } else {
                for content_line in self.streaming_buffer.lines() {
                    lines.push(Line::from(format!("  {}", content_line)));
                }
            }
        }

        lines
    }
}

fn setup_terminal() -> anyhow::Result<Terminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    execute!(std::io::stdout(), EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(std::io::stdout());
    Ok(Terminal::new(backend)?)
}

fn teardown_terminal() -> anyhow::Result<()> {
    disable_raw_mode()?;
    execute!(std::io::stdout(), LeaveAlternateScreen)?;
    Ok(())
}

fn draw(app: &mut TuiApp, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> anyhow::Result<()> {
    terminal.draw(|frame| {
        let area = frame.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(10),
                Constraint::Length(3),
                Constraint::Length(1),
            ])
            .split(area);

        // 标题栏
        let title = Paragraph::new("  alfred — AI Coding Agent  ")
            .style(Style::default().fg(Color::White).bg(Color::DarkGray).add_modifier(Modifier::BOLD));
        frame.render_widget(title, chunks[0]);

        // 消息区域
        let message_lines = app.messages_to_lines();
        let messages_widget = Paragraph::new(message_lines)
            .block(Block::default().borders(Borders::LEFT | Borders::RIGHT).title("Chat"))
            .wrap(Wrap { trim: false });
        frame.render_widget(messages_widget, chunks[1]);

        // 输入框
        let input_text = if app.input.is_empty() {
            "  Type your message... (Enter=send, Esc=quit)".to_string()
        } else {
            format!("> {}", app.input)
        };
        let input_style = if app.input.is_empty() {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default().fg(Color::White)
        };
        let input = Paragraph::new(input_text)
            .block(Block::default().borders(Borders::ALL).title("Input"))
            .style(input_style);
        frame.render_widget(input, chunks[2]);

        // 状态栏
        let status = format!(" model: {} | tools: {} | {} ", app.model_name, app.tool_count, app.status_text);
        let status_bar = Paragraph::new(status).style(Style::default().fg(Color::White).bg(Color::DarkGray));
        frame.render_widget(status_bar, chunks[3]);
    })?;
    Ok(())
}

fn handle_key(app: &mut TuiApp) -> anyhow::Result<Option<String>> {
    if !event::poll(std::time::Duration::from_millis(50))? {
        return Ok(None);
    }
    if let Event::Key(key) = event::read()? {
        if key.kind != KeyEventKind::Press {
            return Ok(None);
        }
        match key.code {
            KeyCode::Esc => {
                if app.is_streaming {
                    // 流式模式下 Esc 只是标记
                } else {
                    app.should_quit = true;
                }
                Ok(None)
            }
            KeyCode::Enter => {
                if app.is_streaming {
                    return Ok(None);
                }
                let text = app.input.clone();
                if !text.trim().is_empty() {
                    app.input.clear();
                    Ok(Some(text))
                } else {
                    Ok(None)
                }
            }
            KeyCode::Backspace => {
                if app.cursor_pos > 0 {
                    app.cursor_pos -= 1;
                    app.input.remove(app.cursor_pos);
                }
                Ok(None)
            }
            KeyCode::Left => {
                if app.cursor_pos > 0 { app.cursor_pos -= 1; }
                Ok(None)
            }
            KeyCode::Right => {
                if app.cursor_pos < app.input.len() { app.cursor_pos += 1; }
                Ok(None)
            }
            KeyCode::Char(c) => {
                app.input.insert(app.cursor_pos, c);
                app.cursor_pos += 1;
                Ok(None)
            }
            _ => Ok(None),
        }
    } else {
        Ok(None)
    }
}

/// 运行 TUI 主循环
pub async fn run_tui(
    provider: Arc<dyn alfred_core::Provider>,
    tools: Arc<alfred_core::ToolRegistry>,
    router: Arc<alfred_core::ModelRouter>,
    prompts: Arc<PromptRegistry>,
    caps: alfred_core::Capabilities,
    loop_opts: alfred_core::LoopOptions,
    model_name: &str,
) -> anyhow::Result<()> {
    let tool_count = tools.list().len();
    let mut terminal = setup_terminal()?;
    terminal.clear()?;

    let mut app = TuiApp::new(model_name, tool_count);
    app.add_message(MessageRole::System, "Welcome to alfred TUI! Type your message and press Enter. Press Esc to quit.");

    let result = tui_main_loop(&mut app, &mut terminal, provider, tools, router, prompts, caps, loop_opts).await;

    teardown_terminal()?;
    result
}

async fn tui_main_loop(
    app: &mut TuiApp,
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    provider: Arc<dyn alfred_core::Provider>,
    tools: Arc<alfred_core::ToolRegistry>,
    router: Arc<alfred_core::ModelRouter>,
    prompts: Arc<PromptRegistry>,
    caps: alfred_core::Capabilities,
    loop_opts: alfred_core::LoopOptions,
) -> anyhow::Result<()> {
    use alfred_proto::{ContentBlock, Message, Role};

    let mut conversation_messages: Vec<Message> = Vec::new();

    loop {
        draw(app, terminal)?;

        if app.is_streaming {
            if event::poll(std::time::Duration::from_millis(50))? {
                if let Event::Key(key) = event::read()? {
                    if key.kind == KeyEventKind::Press && key.code == KeyCode::Esc {
                        app.should_quit = true;
                    }
                }
            }
        } else {
            if let Some(text) = handle_key(app)? {
                app.add_message(MessageRole::User, &text);
                conversation_messages.push(Message {
                    role: Role::User,
                    content: vec![ContentBlock::Text(text)],
                    interrupted: false,
                    metadata: None,
                });

                app.start_streaming();
                draw(app, terminal)?;

                // 构建 session — 复用 headless 的 Session 构建逻辑
                let (steer_tx, steer_rx) = tokio::sync::mpsc::channel::<alfred_core::injection::SteerRequest>(16);
                let (fu_tx, fu_rx) = tokio::sync::mpsc::channel::<String>(16);
                let (nt_tx, nt_rx) = tokio::sync::mpsc::channel::<String>(16);
                let _ = (steer_tx, fu_tx, nt_tx);

                let mut conv = alfred_core::session::Conversation::new();
                for msg in &conversation_messages {
                    conv.append(msg.clone());
                }

                let session = std::sync::Arc::new(parking_lot::RwLock::new(alfred_core::Session {
                    id: alfred_proto::SessionId::new(),
                    conversation: conv,
                    injection: alfred_core::injection::InjectionChannels {
                        steer: steer_rx,
                        interrupt: caps.cancel.clone(),
                        follow_up: fu_rx,
                        next_turn: nt_rx,
                        mode: alfred_core::injection::QueueMode::All,
                        steer_propagation: alfred_core::injection::SteerPropagation::None,
                    },
                    config: alfred_proto::SessionConfig {
                        max_iterations: loop_opts.max_iterations,
                        max_continuations: loop_opts.max_continuations,
                        cost_budget_usd: loop_opts.cost_budget_usd,
                        acceptance_spec: loop_opts.acceptance_spec.clone(),
                        model: loop_opts.model.clone(),
                        fallback_model: loop_opts.fallback_model.clone(),
                        thinking_level: loop_opts.thinking_level,
                    },
                    mode: alfred_proto::SessionMode::Normal,
                    usage: alfred_proto::Usage::zero(),
                    permission_rules: vec![],
                    active_tools: std::collections::HashSet::new(),
                    task_dag_id: None,
                    goal_ref: None,
                    boundary: 0,
                    created_at: chrono::Utc::now(),
                    updated_at: chrono::Utc::now(),
                }));

                // TUI UiSink
                let ui_sink: Arc<dyn alfred_core::UiSink> = Arc::new(TuiUiSink);
                let caps_with_ui = caps.clone_for_spawn().with_ui_sink(ui_sink.clone());

                // 启动 AgentLoop
                let stream = AgentLoop::run_with_prompts(
                    session,
                    provider.clone(),
                    tools.clone(),
                    caps_with_ui,
                    ui_sink,
                    router.clone(),
                    loop_opts.clone(),
                    prompts.clone(),
                );

                use tokio_stream::StreamExt;
                let mut stream = Box::pin(stream);

                while let Some(result) = stream.next().await {
                    match result {
                        Ok(envelope) => {
                            handle_envelope(app, &envelope, terminal)?;
                        }
                        Err(e) => {
                            app.add_message(MessageRole::Error, &format!("Error: {:?}", e));
                            break;
                        }
                    }
                }

                app.finish_streaming();
            }
        }

        if app.should_quit {
            break;
        }
    }

    Ok(())
}

fn handle_envelope(
    app: &mut TuiApp,
    envelope: &alfred_proto::EventEnvelope,
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
) -> anyhow::Result<()> {
    use alfred_proto::AgentEvent;
    match &envelope.payload {
        AgentEvent::MessageDelta { text } => {
            app.append_to_streaming(text);
            draw(app, terminal)?;
        }
        AgentEvent::MessageStart { .. } => {
            app.streaming_buffer.clear();
        }
        AgentEvent::Done { .. } => {
            if !app.streaming_buffer.is_empty() {
                app.add_message(MessageRole::Assistant, &app.streaming_buffer.clone());
                app.streaming_buffer.clear();
            }
        }
        AgentEvent::Error { message, .. } => {
            app.add_message(MessageRole::Error, message);
            draw(app, terminal)?;
        }
        AgentEvent::Usage(usage) => {
            app.status_text = format!("in:{} out:{} ${:.4}", usage.input_tokens, usage.output_tokens, usage.cost_usd);
            draw(app, terminal)?;
        }
        AgentEvent::ToolCallStart { tool_name, .. } => {
            app.status_text = format!("tool: {}", tool_name);
            draw(app, terminal)?;
        }
        AgentEvent::ContextCompacted { new_boundary } => {
            app.add_message(MessageRole::System, &format!("[Context compacted, boundary={}]", new_boundary));
            draw(app, terminal)?;
        }
        _ => {}
    }
    Ok(())
}

/// TUI 专用的 UiSink — 自动批准所有交互
struct TuiUiSink;

#[async_trait::async_trait]
impl alfred_core::UiSink for TuiUiSink {
    async fn emit(&self, _event: &alfred_proto::AgentEvent) {}

    async fn interact(&self, req: &alfred_proto::UiRequest) -> alfred_proto::UiResponse {
        use alfred_proto::*;
        match req {
            UiRequest::PermissionAsk(_) => UiResponse::Permission(PermissionResponse {
                action: PermissionAction::AllowOnce, remember: false,
            }),
            UiRequest::UserQuestion(r) => {
                let answer = r.questions.first().and_then(|q| q.options.first()).map(|o| o.value.clone()).unwrap_or_default();
                let mut answers = std::collections::HashMap::new();
                answers.insert(r.questions.first().map(|q| q.header.clone()).unwrap_or_default(), QuestionAnswer::Other(answer));
                UiResponse::Question(QuestionResponse { answers })
            }
            UiRequest::PlanApproval(_) => UiResponse::PlanApproval(PlanApprovalResponse { action: PlanAction::Approve, modified_plan: None }),
            UiRequest::VerificationPrompt(_) => UiResponse::Verification(VerificationResponse { action: VerificationAction::Accept }),
            _ => UiResponse::Cancelled { reason: CancelReason::UserCancelled },
        }
    }
}
