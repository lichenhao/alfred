//! Shell trait

use async_trait::async_trait;

use crate::sandbox::CommandSpec;

/// Shell trait（抽象命令执行层）
#[async_trait]
pub trait Shell: Send + Sync {
    async fn execute(&self, cmd: &CommandSpec, opts: &ShellOpts) -> Result<ShellOutput, ShellError>;
    fn supported_shells(&self) -> &[ShellKind];
}

/// Shell 类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Bash,
    PowerShell,
    Zsh,
}

/// Shell 执行选项
#[derive(Debug, Clone, Default)]
pub struct ShellOpts {
    pub timeout_ms: Option<u64>,
    pub max_output_bytes: Option<usize>,
    pub env_vars: std::collections::HashMap<String, String>,
    pub cwd: Option<std::path::PathBuf>,
}

/// Shell 执行输出
#[derive(Debug, Clone)]
pub struct ShellOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
}

/// Shell 错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum ShellError {
    #[error("timeout after {0}ms")]
    Timeout(u64),
    #[error("command not found: {0}")]
    NotFound(String),
    #[error("execution failed: {0}")]
    ExecutionFailed(String),
}