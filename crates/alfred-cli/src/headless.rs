//! Headless 模式 — 无 TUI 直接执行 prompt
//!
//! 解析参数 → 构建 engine → 执行 → 输出结果

use anyhow::Result;
use tracing::info;

use crate::cli::CliArgs;

/// 运行 headless 模式
pub async fn run_headless(args: &CliArgs) -> Result<()> {
    let prompt = args.prompt.as_ref()
        .ok_or_else(|| anyhow::anyhow!("headless 模式需要 --prompt 参数"))?;

    let model = args.model.as_ref()
        .map(|s| s.as_str())
        .unwrap_or("sonnet");

    info!("headless 模式: model={}, prompt={}", model, prompt);

    // 解析 slash 命令
    if let Some(cmd) = crate::slash::parse_slash_command(prompt) {
        let output = crate::slash::execute_slash_command(&cmd);
        println!("{}", output);
        return Ok(());
    }

    // 实际实现会构建 AgentLoop + Capabilities 并执行
    // 这里输出 placeholder
    println!("[headless] model={}, prompt={}", model, prompt);
    println!("[headless] (engine 未连接——这是 placeholder 输出)");

    Ok(())
}

/// 运行 server 模式
pub async fn run_server(port: u16) -> Result<()> {
    info!("server 模式: port={}", port);

    use std::sync::Arc;
    use alfred_server::{create_router, SessionManager};

    let state = alfred_server::AppState {
        session_mgr: Arc::new(SessionManager::new()),
    };
    let router = create_router(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", port)).await?;
    info!("server listening on port {}", port);

    axum::serve(listener, router).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::CliArgs;
    use clap::Parser;

    #[tokio::test]
    async fn test_headless_slash_help() {
        let args = CliArgs::try_parse_from(["alfred", "-p", "/help"]).unwrap();
        let result = run_headless(&args).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_headless_slash_model() {
        let args = CliArgs::try_parse_from(["alfred", "-p", "/model opus"]).unwrap();
        let result = run_headless(&args).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_headless_no_prompt() {
        let args = CliArgs::try_parse_from(["alfred"]).unwrap();
        let result = run_headless(&args).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_headless_regular_prompt() {
        let args = CliArgs::try_parse_from(["alfred", "-p", "hello world"]).unwrap();
        let result = run_headless(&args).await;
        assert!(result.is_ok());
    }
}