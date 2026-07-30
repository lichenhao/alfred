//! alfred-cli — 命令行接口
//!
//! clap 参数解析 + headless 模式 + slash command + server 模式 + TUI 模式

pub mod cli;
pub mod headless;
pub mod slash;
pub mod tui;

pub use cli::{CliArgs, Command, ExtensionsAction};
pub use headless::run_headless;
pub use slash::{SlashCommand, parse_slash_command};