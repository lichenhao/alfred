//! ExecutionEnv trait — 执行环境信息

use std::collections::HashMap;
use std::path::Path;

/// 执行环境 trait（提供 cwd / env vars / platform 信息）
pub trait ExecutionEnv: Send + Sync {
    fn cwd(&self) -> &Path;
    fn env_vars(&self) -> &HashMap<String, String>;
    fn platform(&self) -> Platform;
}

/// 平台标识
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    MacOS,
    Windows,
    Wasm,
}