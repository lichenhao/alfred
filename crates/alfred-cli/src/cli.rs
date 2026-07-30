//! CLI 参数定义 — clap derive

use clap::{Parser, Subcommand};

/// alfred — 高性能 Rust Agent SDK CLI
#[derive(Debug, Parser, Clone)]
#[command(name = "alfred", version, about = "High-performance Rust Agent SDK")]
pub struct CliArgs {
    /// 子命令
    #[command(subcommand)]
    pub command: Option<Command>,

    /// headless 模式：直接执行 prompt
    #[arg(short = 'p', long = "prompt")]
    pub prompt: Option<String>,

    /// 指定 model
    #[arg(short = 'm', long = "model")]
    pub model: Option<String>,

    /// 继续 session
    #[arg(long = "continue")]
    pub continue_session: Option<String>,

    /// 恢复 session（--continue 的别名）
    #[arg(long = "resume")]
    pub resume: Option<String>,

    /// server 模式
    #[arg(long = "server")]
    pub server: bool,

    /// server 端口
    #[arg(long = "port", default_value = "8080")]
    pub port: u16,

    /// verbose 日志
    #[arg(short = 'v', long = "verbose")]
    pub verbose: bool,

    /// 工作目录
    #[arg(long = "cwd")]
    pub cwd: Option<String>,
}

/// 子命令
#[derive(Debug, Subcommand, Clone)]
pub enum Command {
    /// 启动 HTTP server
    Serve {
        #[arg(long = "port", default_value = "8080")]
        port: u16,
    },
    /// headless 模式执行 prompt
    Run {
        /// prompt 内容
        prompt: String,
        /// model
        #[arg(short = 'm', long = "model")]
        model: Option<String>,
    },
    /// 继续 session
    Continue {
        /// session ID
        session_id: String,
    },
    /// 列出 sessions
    Sessions,
    /// 插件管理
    Extensions {
        #[command(subcommand)]
        action: ExtensionsAction,
    },
    /// 导入 claude-code 插件
    ImportCc {
        /// 源目录
        source: String,
        /// 目标目录（默认 ~/.alfred/plugins/）
        #[arg(long = "dest")]
        dest: Option<String>,
        /// 插件名
        #[arg(long = "name")]
        name: String,
    },
}

/// 插件管理子命令
#[derive(Debug, Subcommand, Clone)]
pub enum ExtensionsAction {
    /// 列出已加载插件
    List,
    /// 加载插件
    Load {
        path: String,
    },
    /// 卸载插件
    Unload {
        name: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn test_parse_headless_prompt() {
        let args = CliArgs::try_parse_from(["alfred", "-p", "hello world"]).unwrap();
        assert_eq!(args.prompt, Some("hello world".to_string()));
        assert!(!args.server);
    }

    #[test]
    fn test_parse_server_mode() {
        let args = CliArgs::try_parse_from(["alfred", "--server", "--port", "9090"]).unwrap();
        assert!(args.server);
        assert_eq!(args.port, 9090);
    }

    #[test]
    fn test_parse_serve_command() {
        let args = CliArgs::try_parse_from(["alfred", "serve", "--port", "3000"]).unwrap();
        match args.command {
            Some(Command::Serve { port }) => assert_eq!(port, 3000),
            _ => panic!("expected Serve command"),
        }
    }

    #[test]
    fn test_parse_run_command() {
        let args = CliArgs::try_parse_from(["alfred", "run", "test prompt"]).unwrap();
        match args.command {
            Some(Command::Run { prompt, .. }) => assert_eq!(prompt, "test prompt"),
            _ => panic!("expected Run command"),
        }
    }

    #[test]
    fn test_parse_continue_command() {
        let args = CliArgs::try_parse_from(["alfred", "continue", "session-123"]).unwrap();
        match args.command {
            Some(Command::Continue { session_id }) => assert_eq!(session_id, "session-123"),
            _ => panic!("expected Continue command"),
        }
    }

    #[test]
    fn test_parse_extensions_list() {
        let args = CliArgs::try_parse_from(["alfred", "extensions", "list"]).unwrap();
        match args.command {
            Some(Command::Extensions { action }) => {
                match action {
                    ExtensionsAction::List => {}
                    _ => panic!("expected List action"),
                }
            }
            _ => panic!("expected Extensions command"),
        }
    }

    #[test]
    fn test_parse_import_cc() {
        let args = CliArgs::try_parse_from([
            "alfred", "import-cc", "/path/to/cc", "--name", "cc-plugin",
        ]).unwrap();
        match args.command {
            Some(Command::ImportCc { source, name, .. }) => {
                assert_eq!(source, "/path/to/cc");
                assert_eq!(name, "cc-plugin");
            }
            _ => panic!("expected ImportCc command"),
        }
    }

    #[test]
    fn test_parse_model_option() {
        let args = CliArgs::try_parse_from(["alfred", "-p", "test", "-m", "sonnet"]).unwrap();
        assert_eq!(args.model, Some("sonnet".to_string()));
    }

    #[test]
    fn test_parse_verbose() {
        let args = CliArgs::try_parse_from(["alfred", "-v", "-p", "test"]).unwrap();
        assert!(args.verbose);
    }
}