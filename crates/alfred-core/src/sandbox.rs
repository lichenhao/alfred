//! SandboxEngine trait + AccessMode/CommandSpec/SandboxProfile

use std::path::Path;

use async_trait::async_trait;

use alfred_proto::SandboxError;

/// 沙箱引擎 trait — 路径/命令/网络安全验证
#[async_trait]
pub trait SandboxEngine: Send + Sync {
    async fn validate_path(&self, path: &Path, mode: AccessMode) -> Result<(), SandboxError>;
    async fn validate_command(&self, cmd: &CommandSpec) -> Result<(), SandboxError>;
    async fn validate_network(&self, target: &str) -> Result<(), SandboxError>;
    fn platform_profile(&self) -> SandboxProfile;
}

/// 访问模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessMode {
    Read,
    Write,
    Execute,
}

/// 命令规格
#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// 沙箱平台 profile
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxProfile {
    Seatbelt,
    Bubblewrap,
    AppContainer,
    None,
}