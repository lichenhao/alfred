//! 本地 LLM 配置 — 纯黑盒，不依赖任何 alfred crate
//!
//! 优先级：项目 .alfred/config.local.toml → ~/.alfred/config.toml
//! Token 来源：环境变量 → metacode auth.json（本地调试用）

use std::path::{Path, PathBuf};
use serde::Deserialize;

/// LLM 配置
#[derive(Debug, Clone, Deserialize)]
pub struct LlmConfig {
    pub base_url: String,
    pub model: String,
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    #[serde(default = "default_token_env")]
    pub token_env: String,
    pub profile_id: Option<String>,
}

fn default_auth_mode() -> String { "bearer".to_string() }
fn default_token_env() -> String { "ALFRED_LLM_TOKEN".to_string() }

/// 完整配置文件
#[derive(Debug, Clone, Deserialize)]
pub struct EvalConfig {
    pub llm: LlmConfig,
}

/// ~/.alfred 目录
pub fn alfred_home() -> PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .expect("HOME or USERPROFILE not set");
    Path::new(&home).join(".alfred")
}

/// 项目根目录下的 .alfred 目录（从 CARGO_MANIFEST_DIR 向上找）
fn project_alfred_dir() -> Option<PathBuf> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent()? // benches
        .parent()?;                     // 项目根
    let dir = root.join(".alfred");
    if dir.is_dir() { Some(dir) } else { None }
}

/// 候选配置文件路径（按优先级）
fn config_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = project_alfred_dir() {
        paths.push(dir.join("config.local.toml"));
        paths.push(dir.join("config.toml"));
    }
    paths.push(alfred_home().join("config.toml"));
    paths
}

/// 加载配置
pub fn load_config() -> Option<EvalConfig> {
    for path in config_candidates() {
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = toml::from_str::<EvalConfig>(&content) {
                eprintln!("[config] loaded from {}", path.display());
                return Some(cfg);
            }
        }
    }
    None
}

/// 从环境变量或 metacode auth.json 读取 token
pub fn load_token(config: &LlmConfig) -> Option<String> {
    if let Ok(v) = std::env::var(&config.token_env) {
        if !v.is_empty() {
            return Some(v);
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    let auth_path = Path::new(&home).join(".metacode").join("auth.json");
    let content = std::fs::read_to_string(&auth_path).ok()?;
    let auth: serde_json::Value = serde_json::from_str(&content).ok()?;
    let token = auth.get("tokens")
        .and_then(|t| t.get("access_token"))
        .and_then(|v| v.as_str())?
        .to_string();
    if !token.is_empty() {
        eprintln!("[config] token loaded from ~/.metacode/auth.json");
        Some(token)
    } else {
        None
    }
}

/// 检查配置和 token 是否可用
pub fn ensure_config() -> Option<EvalConfig> {
    let config = load_config()?;
    if load_token(&config.llm).is_none() {
        eprintln!("⚠ No LLM token found — skipping eval test");
        return None;
    }
    Some(config)
}