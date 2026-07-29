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
            todo!("Continue session: requires SessionStore integration to restore session state");
        }
        Some(Command::Sessions) => {
            todo!("Sessions: requires SessionStore integration to list persisted sessions");
        }
        Some(Command::Extensions { action }) => {
            use alfred_cli::cli::ExtensionsAction;
            match action {
                ExtensionsAction::List => {
                    println!("Extensions:");
                }
                ExtensionsAction::Load { path } => {
                    println!("Loading extension from: {}", path);
                }
                ExtensionsAction::Unload { name } => {
                    println!("Unloading extension: {}", name);
                }
            }
        }
        Some(Command::ImportCc { source, dest, name }) => {
            println!("Importing cc plugin: {} from {}", name, source);
            if let Some(d) = dest {
                println!("  dest: {}", d);
            }
        }
        None => {
            // 无子命令
            if args.server {
                run_server(args.port).await?;
            } else if let Some(_prompt) = &args.prompt {
                alfred_cli::run_headless(&args).await?;
            } else {
                // 无参数 → 打印 help
                println!("alfred — High-performance Rust Agent SDK");
                println!();
                println!("Usage:");
                println!("  alfred -p \"prompt\"       Run headless mode");
                println!("  alfred run \"prompt\"      Run headless mode (subcommand)");
                println!("  alfred serve --port 8080  Start HTTP server");
                println!("  alfred sessions           List sessions");
                println!("  alfred extensions list    List extensions");
                println!();
                println!("Options:");
                println!("  -v, --verbose             Verbose logging");
                println!("  -m, --model <model>       Specify model");
                println!("  --cwd <dir>               Working directory");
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