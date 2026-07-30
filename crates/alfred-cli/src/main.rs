//! alfred CLI — 二进制入口点
//!
//! Usage:
//!   alfred                       # 交互模式（未来 TUI）
//!   alfred -p "prompt"           # headless 模式
//!   alfred run "prompt"          # headless 模式（子命令形式）
//!   alfred serve --port 8080     # server 模式
//!   alfred sessions              # 列出 sessions
//!   alfred extensions list       # 插件管理

use clap::Parser;

use alfred_cli::CliArgs;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = CliArgs::parse();

    // 初始化日志
    let level = if args.verbose {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    };
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    // 分派
    use alfred_cli::cli::Command;
    match &args.command {
        Some(Command::Serve { port }) => {
            run_server(*port).await?;
        }
        Some(Command::Run { prompt, model }) => {
            let mut headless_args = args.clone();
            headless_args.prompt = Some(prompt.clone());
            if let Some(m) = model {
                headless_args.model = Some(m.clone());
            }
            alfred_cli::run_headless(&headless_args).await?;
        }
        Some(Command::Continue { session_id }) => {
            tracing::info!("continuing session: {}", session_id);
            use alfred_infra::SqliteSessionStore;
            use alfred_core::session::SessionStore;
            use alfred_proto::SessionId;

            let db_path = alfred_cli::headless::alfred_home().join("sessions.db");
            match SqliteSessionStore::open(&db_path) {
                Ok(store) => {
                    let sid = SessionId(session_id.clone());
                    match store.load(&sid).await {
                        Ok(sess) => {
                            tracing::info!(
                                session_id = %session_id,
                                messages = sess.conversation.messages.len(),
                                "session loaded, resuming with run_headless"
                            );
                            // 恢复 session：用保存的 cwd + model 启动 headless
                            // 从恢复的 session 提取配置
                            let cwd = std::env::current_dir().unwrap_or_default();
                            let mut headless_args = args.clone();
                            headless_args.prompt = None; // continue 模式不传 prompt，进入交互
                            headless_args.cwd = Some(cwd.to_string_lossy().to_string());
                            // TODO: 完整恢复需要把 session 的 conversation 注入 headless 的 InMemorySess
                            // 当前版本至少让 headless 启动，用户可以在恢复的上下文中继续工作
                            println!(
                                "Resuming session {} ({} messages restored). Starting headless mode...",
                                session_id,
                                sess.conversation.messages.len()
                            );
                            // 不直接调用 run_headless，因为需要把恢复的 messages 注入
                            // 作为过渡方案，打印恢复的消息摘要供用户参考
                            for (i, msg) in sess.conversation.active_messages().iter().enumerate() {
                                let role = match msg.role {
                                    alfred_proto::Role::User => "User",
                                    alfred_proto::Role::Assistant => "Assistant",
                                    _ => "System",
                                };
                                let preview: String = msg.content.iter()
                                    .filter_map(|c| match c {
                                        alfred_proto::ContentBlock::Text(t) => Some(t.as_str()),
                                        _ => None,
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .chars()
                                    .take(100)
                                    .collect();
                                if !preview.is_empty() {
                                    println!("  [{}] {}: {}", i, role, preview);
                                }
                            }
                            println!("Session restored. Use 'alfred -p \"<prompt>\"' to continue with a new prompt.");
                        }
                        Err(e) => {
                            eprintln!("Session not found: {} ({:?})", session_id, e);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Failed to open session store at {}: {:?}", db_path.display(), e);
                }
            }
        }
        Some(Command::Sessions) => {
            use alfred_infra::SqliteSessionStore;
            use alfred_core::session::{SessionStore, SessionFilter};

            let db_path = alfred_cli::headless::alfred_home().join("sessions.db");
            match SqliteSessionStore::open(&db_path) {
                Ok(store) => {
                    match store.list(&SessionFilter::default()).await {
                        Ok(sessions) => {
                            if sessions.is_empty() {
                                println!("No sessions found.");
                            } else {
                                println!(
                                    "{:<40} {:<20} {:<6} {:<8}",
                                    "ID", "Updated", "Msgs", "Tokens"
                                );
                                for meta in &sessions {
                                    println!(
                                        "{:<40} {:<20} {:<6} {:<8}",
                                        meta.id.as_str(),
                                        meta.updated_at.format("%Y-%m-%d %H:%M"),
                                        meta.message_count,
                                        meta.total_tokens
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            println!("Failed to list sessions: {:?}", e);
                        }
                    }
                }
                Err(e) => {
                    println!("Failed to open session store at {}: {:?}", db_path.display(), e);
                }
            }
        }
        Some(Command::Extensions { action }) => {
            use alfred_cli::cli::ExtensionsAction;
            use alfred_extensions::PluginLoader;

            match action {
                ExtensionsAction::List => {
                    let loader = PluginLoader::new();
                    let plugins_dir = alfred_cli::headless::alfred_home().join("plugins");
                    if plugins_dir.is_dir() {
                        if let Err(e) = loader.load_dir(&plugins_dir) {
                            println!("Error loading plugins: {}", e);
                        }
                    }
                    let plugins = loader.list();
                    if plugins.is_empty() {
                        println!("No extensions loaded.");
                    } else {
                        println!("Extensions:");
                        for name in &plugins {
                            println!("  {}", name);
                        }
                    }
                }
                ExtensionsAction::Load { path } => {
                    let loader = PluginLoader::new();
                    let path = std::path::Path::new(path);
                    match loader.load_dir(path) {
                        Ok(loaded) => {
                            if loaded.is_empty() {
                                println!("No plugins found at {}", path.display());
                            } else {
                                println!("Loaded {} plugin(s):", loaded.len());
                                for name in &loaded {
                                    println!("  {}", name);
                                }
                            }
                        }
                        Err(e) => {
                            println!("Error loading plugins from {}: {}", path.display(), e);
                        }
                    }
                }
                ExtensionsAction::Unload { name } => {
                    // Unload requires a persistent loader registry (server mode).
                    // In CLI mode each invocation creates a fresh loader.
                    println!(
                        "Cannot unload '{}' in CLI mode. Unload is only available in server mode with a persistent plugin registry.",
                        name
                    );
                }
            }
        }
        Some(Command::ImportCc { source, dest, name }) => {
            use alfred_extensions::import_claude_code;

            let src_path = std::path::Path::new(source);
            let dest_dir = match dest {
                Some(d) => std::path::PathBuf::from(d),
                None => alfred_cli::headless::alfred_home().join("plugins"),
            };
            match import_claude_code(src_path, &dest_dir, name) {
                Ok(plugin_dir) => {
                    println!("Imported plugin '{}' to {}", name, plugin_dir.display());
                }
                Err(e) => {
                    println!("Error importing plugin: {}", e);
                }
            }
        }
        None => {
            // 无子命令
            if args.server {
                run_server(args.port).await?;
            } else if let Some(_prompt) = &args.prompt {
                alfred_cli::run_headless(&args).await?;
            } else {
                // 无参数 → 启动 TUI 交互模式
                run_tui(&args).await?;
            }
        }
    }

    Ok(())
}

/// 启动 HTTP server
async fn run_server(port: u16) -> anyhow::Result<()> {
    tracing::info!("starting server on port {}", port);

    use alfred_server::{AppState, EngineHandle};
    use std::sync::Arc;

    // 从本地配置构建真实 engine（支持 .alfred/config.local.toml）
    let workdir = std::env::current_dir()?;
    let llm_config = alfred_cli::headless::load_llm_config();

    let state = if let Some(cfg) = &llm_config {
        // 从环境变量或 metacode auth.json 加载 token
        let token = alfred_cli::headless::load_token(cfg);
        if token.is_some() {
            tracing::info!("token loaded for server mode");
        }
        let engine = EngineHandle::new_from_llm_config(
            workdir.clone(),
            &cfg.base_url,
            &cfg.model,
            &cfg.auth_mode,
            token.as_deref(),
            cfg.profile_id.as_deref(),
        );
        AppState {
            session_mgr: Arc::new(alfred_server::SessionManager::new()),
            engine: Arc::new(engine),
            goal_channels: Arc::new(dashmap::DashMap::new()),
        }
    } else {
        tracing::warn!("no LLM config found, using production engine with default provider");
        let engine = EngineHandle::new_production(workdir.clone());
        AppState {
            session_mgr: Arc::new(alfred_server::SessionManager::new()),
            engine: Arc::new(engine),
            goal_channels: Arc::new(dashmap::DashMap::new()),
        }
    };

    let app = alfred_server::create_router(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", port)).await?;
    tracing::info!("server listening on http://0.0.0.0:{}", port);
    axum::serve(listener, app).await?;

    Ok(())
}

/// 启动 TUI 交互模式
async fn run_tui(args: &alfred_cli::CliArgs) -> anyhow::Result<()> {
    tracing::info!("starting TUI mode");

    use std::sync::Arc;
    use alfred_core::{
        ToolRegistry, PromptRegistry, register_default_sections,
        ModelCatalog, ModelRouter,
    };
    use alfred_proto::{
        ModelDesc, ModelTier, ModelCaps, Pricing, ThinkingSpec,
        ThinkingFormat, ThinkingLevel, ThinkingLevelMap, RouterConfig,
        ComplexityRouting, ComplexityAssessor, SubagentModelPolicy,
    };
    use alfred_core::LoopOptions;

    // 加载 LLM 配置
    let llm_config = alfred_cli::headless::load_llm_config();
    let model_name = args.model.clone()
        .or_else(|| llm_config.as_ref().map(|c| c.model.clone()))
        .unwrap_or_else(|| "claude-sonnet-4-20250514".to_string());

    // 构建 provider
    let provider: Arc<dyn alfred_core::Provider> = if let Some(cfg) = &llm_config {
        let token = alfred_cli::headless::load_token(cfg);
        let p = if cfg.auth_mode == "bearer" {
            alfred_infra::AnthropicProvider::with_bearer_auth(&cfg.base_url)
        } else {
            alfred_infra::AnthropicProvider::with_base_url(&cfg.base_url)
        };
        let p = if let Some(pid) = &cfg.profile_id { p.with_profile_id(pid) } else { p };
        // 注入 credential 到 loop_opts（通过 args 携带）
        let _ = token;
        Arc::new(p)
    } else {
        Arc::new(
            alfred_infra::AnthropicProvider::from_env()
                .unwrap_or_else(|| alfred_infra::AnthropicProvider::new())
        )
    };

    // 工具注册
    let tools = Arc::new(ToolRegistry::new());
    {
        use alfred_tools::*;
        tools.register("Read", Arc::new(ReadTool::new()));
        tools.register("Write", Arc::new(WriteTool::new()));
        tools.register("Edit", Arc::new(EditTool::new()));
        tools.register("Glob", Arc::new(GlobTool::new()));
        tools.register("Grep", Arc::new(GrepTool::new()));
        tools.register("Bash", Arc::new(BashTool::new()));
        tools.register("Task", Arc::new(TaskTool::new()));
        tools.register("MemoryStore", Arc::new(MemoryStoreTool::new()));
        tools.register("AskUser", Arc::new(AskUserTool::new()));
        tools.register("WebSearch", Arc::new(WebSearchTool::new()));
        tools.register("WebFetch", Arc::new(WebFetchTool::new()));
        tools.register("Skill", Arc::new(SkillTool::new()));
        tools.register("PlanGate", Arc::new(PlanGateTool::new()));
    }

    // Prompt registry
    let prompts = Arc::new({
        let reg = PromptRegistry::new();
        register_default_sections(&reg);
        reg
    });

    // Model catalog + router
    let catalog = Arc::new(ModelCatalog::new());
    catalog.register(ModelDesc {
        id: model_name.clone(), provider: "anthropic".to_string(),
        display_name: model_name.clone(), tier: ModelTier::Standard,
        context_window: 200000, max_output_tokens: 16384,
        pricing: Pricing { input_per_mtok: 3.0, output_per_mtok: 15.0, cache_write_per_mtok: 3.75, cache_read_per_mtok: 0.3 },
        caps: ModelCaps { supports_vision: true, supports_tool_use: true, supports_cache_control: true, supports_parallel_tool_use: true, supports_thinking: false, supports_json_mode: false },
        thinking: ThinkingSpec { format: ThinkingFormat::None, level_map: ThinkingLevelMap::default(), default_level: ThinkingLevel::Off },
        aliases: vec![],
    });
    let router = Arc::new(ModelRouter::new(catalog, RouterConfig {
        default_model: model_name.clone(),
        fallback_model: None,
        task_routing: std::collections::HashMap::new(),
        complexity_routing: ComplexityRouting { enabled: false, assessor: ComplexityAssessor::Heuristic, rules: vec![] },
        subagent_model: SubagentModelPolicy::Inherit,
    }));

    // AgentTool
    {
        use alfred_tools::AgentTool;
        let agent_tool = AgentTool::new_with_deps(
            provider.clone(),
            router.clone(),
            prompts.clone(),
            tools.clone(),
        );
        tools.register("Agent", Arc::new(agent_tool));
    }

    // Capabilities — 复用 headless 的构建逻辑
    let (steer_tx_t, steer_rx_t) = tokio::sync::mpsc::channel::<alfred_core::injection::SteerRequest>(16);
    let (fu_tx_t, fu_rx_t) = tokio::sync::mpsc::channel::<String>(16);
    let (nt_tx_t, nt_rx_t) = tokio::sync::mpsc::channel::<String>(16);
    let _ = (steer_tx_t, fu_tx_t, nt_tx_t);
    let caps = alfred_cli::headless::build_headless_caps(
        steer_rx_t, fu_rx_t, nt_rx_t,
        tokio_util::sync::CancellationToken::new(),
    );

    // LoopOptions
    let mut opts = LoopOptions::with_defaults();
    opts.model = Some(model_name.clone());
    if let Some(cfg) = &llm_config {
        opts.credential = alfred_cli::headless::load_token(cfg)
            .map(|token| alfred_proto::Credential::OAuth { token, refresh_token: None })
            .unwrap_or(alfred_proto::Credential::None);
    }

    // 启动 TUI
    alfred_cli::tui::run_tui(
        provider,
        tools,
        router,
        prompts,
        caps,
        opts,
        &model_name,
    ).await
}