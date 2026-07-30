//! 真实 LLM 黑盒测试 harness
//!
//! 复用 integration_harness 的全部真实组件（RealFs/RealShell/RealExecEnv/Session/...）
//! 仅替换 Provider: ScriptedProvider → 真实 Metask AnthropicProvider (Bearer token)
//!
//! 从 ~/.metacode/auth.json 读取 OAuth token，通过 Metask 端点调用真实 LLM。
//! LLM 自主决策工具调用，通过日志/记忆/调用链还原现场验证。
//!
//! 此模块为多个测试目标共享编译，不同测试使用不同子集，未使用部分预期产生 dead_code。

#![expect(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::RwLock;
use tokio_util::sync::CancellationToken;

use alfred_core::{
    AgentLoop, Capabilities, Conversation, InjectionChannels, LoopOptions,
    MemoryEngine, PermissionEngine, PromptRegistry, SandboxEngine, Session, SessionMode, ToolRegistry, register_default_sections,
};
use alfred_proto::{
    AgentEvent, ContentBlock, Credential, Message, Role, SessionConfig, SessionId, Usage,
};

// ═══════════════════════════════════════════════════════════════
// 复用 integration_harness 中的真实组件定义
// ═══════════════════════════════════════════════════════════════

pub use crate::integration_harness::{
    RealFs, RealShell, RealExecEnv, AllowAllPermission, NoopSandbox,
    StaticConfig, CollectingUiSink, real_session_handle,
    register_all_tools,
};

// ═══════════════════════════════════════════════════════════════
// RealLlmEnv — 真实 LLM 测试环境
// ═══════════════════════════════════════════════════════════════

pub struct RealLlmEnv {
    pub caps: Capabilities,
    pub tools: Arc<ToolRegistry>,
    pub prompts: Arc<PromptRegistry>,
    pub session: Arc<RwLock<Session>>,
    pub ui: Arc<CollectingUiSink>,
    pub event_log: Option<Arc<alfred_infra::SqliteEventLog>>,
    pub memory: Arc<dyn MemoryEngine>,
    pub workdir: PathBuf,
}

pub struct RealLlmBuilder {
    workdir: PathBuf,
}

impl RealLlmBuilder {
    pub fn new(workdir: PathBuf) -> Self {
        Self { workdir }
    }

    pub fn build(self) -> RealLlmEnv {
        std::fs::create_dir_all(&self.workdir).ok();

        let fs = Arc::new(RealFs::new(self.workdir.clone()));
        let shell = Arc::new(RealShell::new(self.workdir.clone()));
        let exec_env = Arc::new(RealExecEnv::new(self.workdir.clone()));
        let session_handle = Arc::new(real_session_handle(&self.workdir));
        let permission: Arc<dyn PermissionEngine> = Arc::new(AllowAllPermission);
        let sandbox: Arc<dyn SandboxEngine> = Arc::new(NoopSandbox);
        let config = Arc::new(StaticConfig::new("glm-5.2"));

        // Memory — 真实 SQLite
        let db_path = self.workdir.join("memory.db");
        let memory: Arc<dyn MemoryEngine> =
            Arc::new(alfred_memory::SqliteMemoryEngine::open(&db_path).unwrap());

        // Perception
        let perception: Arc<dyn alfred_core::PerceptionEngine> =
            Arc::new(alfred_perception::FileBasedPerceptionEngine::new(&self.workdir));

        // Event log — 真实 SQLite in-memory
        let event_log = Arc::new(
            alfred_infra::SqliteEventLog::in_memory("real-llm-test".to_string()).unwrap(),
        );
        let event_sink: Arc<dyn alfred_core::EventSink> =
            event_log.clone() as Arc<dyn alfred_core::EventSink>;

        // Tools — 注册全部真实工具
        let tools = ToolRegistry::new();
        register_all_tools(&tools);
        let tools = Arc::new(tools);

        // Prompts
        let prompts = PromptRegistry::new();
        register_default_sections(&prompts);
        let prompts = Arc::new(prompts);

        // Capabilities
        let caps = Capabilities {
            fs,
            shell,
            exec_env,
            session: session_handle,
            permission,
            sandbox,
            memory: memory.clone(),
            perception,
            verification: Arc::new(alfred_verification::DefaultVerificationEngine::new()),
            mcp: Arc::new(alfred_core::EmptyMcpRegistry),
            hooks: Arc::new(alfred_core::HookRegistry::new()),
            compactor: Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
            config,
            cancel: CancellationToken::new(),
            event_sink,
            ui_sink: Arc::new(alfred_core::NoopUiSink),
            provider: None,
        };

        // Session
        let session = Arc::new(RwLock::new(Session {
            id: SessionId::new(),
            conversation: Conversation::new(),
            config: SessionConfig {
                model: None,
                fallback_model: None,
                thinking_level: None,
                max_iterations: 50,
                max_continuations: 5,
                cost_budget_usd: None,
                acceptance_spec: None,
            },
            usage: Usage::zero(),
            permission_rules: vec![],
            active_tools: std::collections::HashSet::new(),
            task_dag_id: None,
            goal_ref: None,
            mode: SessionMode::Normal,
            injection: InjectionChannels {
                steer: tokio::sync::mpsc::channel(1).1,
                interrupt: CancellationToken::new(),
                follow_up: tokio::sync::mpsc::channel(1).1,
                next_turn: tokio::sync::mpsc::channel(1).1,
                mode: alfred_core::QueueMode::All,
                steer_propagation: alfred_core::SteerPropagation::None,
            },
            boundary: 0,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }));

        let ui = Arc::new(CollectingUiSink::new());

        RealLlmEnv {
            caps,
            tools,
            prompts,
            session,
            ui,
            event_log: Some(event_log),
            memory,
            workdir: self.workdir,
        }
    }
}

// ═══════════════════════════════════════════════════════════════
// Metask OAuth — 从 ~/.metacode/auth.json 读取 token
// ═══════════════════════════════════════════════════════════════

/// 从 ~/.metacode/auth.json 读取 OAuth access token
pub fn load_metask_token() -> Option<String> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    let auth_path = Path::new(&home).join(".metacode").join("auth.json");
    let content = std::fs::read_to_string(&auth_path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&content).ok()?;
    json.get("tokens")
        .and_then(|t| t.get("access_token"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 从 ~/.metacode/auth.json 读取 OAuth profile ID
pub fn load_metask_profile_id() -> Option<String> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    let auth_path = Path::new(&home).join(".metacode").join("auth.json");
    let content = std::fs::read_to_string(&auth_path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&content).ok()?;
    json.get("profile")
        .and_then(|p| p.get("id"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 构造真实 Metask Provider（Bearer token + X-Metacode-Profile-Id）
pub fn create_metask_provider() -> alfred_infra::AnthropicProvider {
    let provider = alfred_infra::AnthropicProvider::with_bearer_auth("https://napi.metask-ai.com");
    if let Some(profile_id) = load_metask_profile_id() {
        provider.with_profile_id(&profile_id)
    } else {
        provider
    }
}

/// 构造 LoopOptions，注入 OAuth credential
pub fn real_loop_options() -> LoopOptions {
    let mut opts = LoopOptions::with_defaults();
    opts.model = Some("glm-5.2".to_string());
    opts.max_iterations = 15;
    opts.credential = load_metask_token()
        .map(|token| Credential::OAuth {
            token,
            refresh_token: None,
        })
        .unwrap_or(Credential::None);
    opts
}

// ═══════════════════════════════════════════════════════════════
// run_real_agent — 真实 LLM 驱动的 AgentLoop
// ═══════════════════════════════════════════════════════════════

pub async fn run_real_agent(env: &RealLlmEnv, user_message: &str) -> Vec<AgentEvent> {
    // 注入 user 消息
    {
        let mut sess = env.session.write();
        sess.conversation.append(Message {
            role: Role::User,
            content: vec![ContentBlock::Text(user_message.to_string())],
            interrupted: false,
            metadata: None,
        });
    }

    // Model catalog + router
    use alfred_core::{ModelCatalog, ModelRouter};
    use alfred_proto::{
        ComplexityAssessor, ComplexityRouting, ModelCaps, ModelDesc, ModelTier, Pricing,
        RouterConfig, SubagentModelPolicy, ThinkingFormat, ThinkingLevel, ThinkingLevelMap,
        ThinkingSpec,
    };
    let catalog = Arc::new(ModelCatalog::new());
    catalog.register(ModelDesc {
        id: "glm-5.2".to_string(),
        provider: "metask".to_string(),
        display_name: "GLM-5.2".to_string(),
        tier: ModelTier::Standard,
        context_window: 128000,
        max_output_tokens: 8192,
        pricing: Pricing {
            input_per_mtok: 0.0,
            output_per_mtok: 0.0,
            cache_write_per_mtok: 0.0,
            cache_read_per_mtok: 0.0,
        },
        caps: ModelCaps {
            supports_vision: false,
            supports_tool_use: true,
            supports_cache_control: false,
            supports_parallel_tool_use: true,
            supports_thinking: false,
            supports_json_mode: false,
        },
        thinking: ThinkingSpec {
            format: ThinkingFormat::None,
            level_map: ThinkingLevelMap::default(),
            default_level: ThinkingLevel::Off,
        },
        aliases: vec!["glm".to_string()],
    });
    let router = Arc::new(ModelRouter::new(
        catalog,
        RouterConfig {
            default_model: "glm-5.2".to_string(),
            fallback_model: None,
            task_routing: std::collections::HashMap::new(),
            complexity_routing: ComplexityRouting {
                enabled: false,
                assessor: ComplexityAssessor::Heuristic,
                rules: vec![],
            },
            subagent_model: SubagentModelPolicy::Inherit,
        },
    ));

    let provider = Arc::new(create_metask_provider());
    let opts = real_loop_options();

    let mut stream = AgentLoop::run_with_prompts(
        env.session.clone(),
        provider,
        env.tools.clone(),
        env.caps.clone_for_spawn(),
        env.ui.clone(),
        router,
        opts,
        env.prompts.clone(),
    );

    let mut events = Vec::new();
    use futures::StreamExt;
    while let Some(result) = stream.next().await {
        match result {
            Ok(envelope) => {
                let is_done = matches!(envelope.payload, AgentEvent::Done { .. });
                events.push(envelope.payload);
                if is_done {
                    break;
                }
            }
            Err(e) => {
                eprintln!("[real_agent] stream error: {:?}", e);
                // 也作为 Error 事件记录
                events.push(AgentEvent::Error {
                    class: alfred_proto::ErrorClass::Irreversible,
                    message: format!("{:?}", e),
                    context: serde_json::Value::Null,
                });
                break;
            }
        }
    }
    events
}

// ═══════════════════════════════════════════════════════════════
// 现场还原工具 — 从日志/事件链/记忆中提取证据
// ═══════════════════════════════════════════════════════════════

pub fn extract_tool_calls(events: &[AgentEvent]) -> Vec<(String, serde_json::Value)> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolCall(tc) => Some((tc.name.clone(), tc.input.clone())),
            _ => None,
        })
        .collect()
}

pub fn extract_tool_results(events: &[AgentEvent]) -> Vec<(bool, String)> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolResult(r) => {
                let text = r
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text(t) => Some(t.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("");
                Some((r.is_error, text))
            }
            _ => None,
        })
        .collect()
}

pub fn extract_llm_text(events: &[AgentEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::MessageDelta { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct TraceEntry {
    pub event_type: String,
    pub source: String,
    pub payload: serde_json::Value,
    pub trace_id: String,
    pub seq: u64,
}

pub fn extract_trace_chain(event_log: &alfred_infra::SqliteEventLog) -> Vec<TraceEntry> {
    let trace = event_log.load_all().unwrap_or_default();
    trace
        .iter()
        .map(|t| TraceEntry {
            event_type: t.event_type.clone(),
            source: t.source.clone(),
            payload: t.payload.clone(),
            trace_id: t.trace_id.clone(),
            seq: t.seq,
        })
        .collect()
}

pub fn print_forensic_report(events: &[AgentEvent], trace: &[TraceEntry], workdir: &Path) {
    println!("\n══════════════════════════════════════════════════════════════");
    println!("Forensic Report (现场还原)");
    println!("══════════════════════════════════════════════════════════════");

    println!("\n[Event Chain] {} events", events.len());
    for (i, e) in events.iter().enumerate() {
        let name = match e {
            AgentEvent::MessageStart { .. } => "MessageStart",
            AgentEvent::MessageDelta { .. } => "MessageDelta",
            AgentEvent::MessageStop => "MessageStop",
            AgentEvent::ToolCall { .. } => "ToolCall",
            AgentEvent::ToolResult { .. } => "ToolResult",
            AgentEvent::Usage { .. } => "Usage",
            AgentEvent::Done { .. } => "Done",
            AgentEvent::Error { .. } => "Error",
            AgentEvent::MemoryRecall { .. } => "MemoryRecall",
            _ => "Other",
        };
        print!("  [{}] {}", i, name);
        match e {
            AgentEvent::ToolCall(tc) => print!(" tool={}", tc.name),
            AgentEvent::ToolResult(r) => print!(" is_error={}", r.is_error),
            AgentEvent::MessageDelta { text } => print!(" text_len={}", text.len()),
            AgentEvent::Error { message, .. } => print!(" error_msg={}", message),
            AgentEvent::Usage(usage) => print!(" tokens=in:{} out:{}", usage.input_tokens, usage.output_tokens),
            _ => {}
        }
        println!();
    }

    let tool_calls = extract_tool_calls(events);
    println!("\n[Tool Calls] {}", tool_calls.len());
    for (i, (name, input)) in tool_calls.iter().enumerate() {
        let input_str = serde_json::to_string(input).unwrap_or_default();
        let preview = if input_str.len() > 120 { input_str.chars().take(120).collect::<String>() } else { input_str.clone() };
        println!("  [{}] {} {}", i, name, preview);
    }

    let tool_results = extract_tool_results(events);
    println!("\n[Tool Results] {}", tool_results.len());
    for (i, (is_error, text)) in tool_results.iter().enumerate() {
        let preview = if text.len() > 100 { text.chars().take(100).collect::<String>() } else { text.clone() };
        println!("  [{}] error={} {}", i, is_error, preview);
    }

    let llm_text = extract_llm_text(events);
    println!("\n[LLM Text Output] length={}", llm_text.len());
    if !llm_text.is_empty() {
        let preview = if llm_text.len() > 300 { llm_text.chars().take(300).collect::<String>() } else { llm_text.clone() };
        println!("  {}", preview);
    }

    println!("\n[Trace Chain] {} entries", trace.len());
    for t in trace.iter().take(40) {
        println!("  [seq={}] {} source={}", t.seq, t.event_type, t.source);
    }
    if trace.len() > 40 {
        println!("  ... {} more", trace.len() - 40);
    }

    println!("\n[Workdir Files]");
    if let Ok(entries) = std::fs::read_dir(workdir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let path = entry.path();
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            println!("  {} ({} bytes)", name.to_string_lossy(), size);
        }
    }

    println!("\n══════════════════════════════════════════════════════════════\n");
}