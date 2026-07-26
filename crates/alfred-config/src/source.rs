//! ConfigSource struct + 6 层来源加载（ARCHITECTURE §5.2）。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ConfigError;

/// 单一配置来源的元信息（ARCHITECTURE §5.4 ConfigSource）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigSource {
    pub name: String,
    pub priority: u32,
    pub path: Option<PathBuf>,
    pub trusted: bool,
}

impl ConfigSource {
    pub fn new(name: impl Into<String>, priority: u32, path: Option<PathBuf>, trusted: bool) -> Self {
        Self { name: name.into(), priority, path, trusted }
    }
}

/// 6 层来源的标准优先级常量（ARCHITECTURE §5.2 优先级表）。
pub mod priority {
    pub const DEFAULTS: u32 = 0;
    pub const USER: u32 = 1;
    pub const PROJECT: u32 = 2;
    pub const LOCAL: u32 = 3;
    pub const ENV: u32 = 4;
    pub const CLI: u32 = 5;
    /// 插件层（仅插件自身命名空间，本 crate 不直接消费）。
    pub const PLUGIN: u32 = 6;
}

/// 一层来源加载后的载荷：元信息 + 解析出的 JSON 值。
#[derive(Debug, Clone)]
pub struct SourceLayer {
    pub source: ConfigSource,
    pub value: serde_json::Value,
}

impl SourceLayer {
    pub fn new(source: ConfigSource, value: serde_json::Value) -> Self {
        Self { source, value }
    }
}

/// 读取并解析单个 TOML 配置文件为 JSON Value；文件缺失返回 `None`。
pub fn load_toml_file(path: &Path) -> Result<Option<serde_json::Value>, ConfigError> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(path)
        .map_err(|e| ConfigError::Io { path: path.display().to_string(), source: e })?;
    let parsed: toml::Value = toml::from_str(&raw)
        .map_err(|e| ConfigError::Parse { path: path.display().to_string(), source: e })?;
    let json = toml_to_json(parsed);
    Ok(Some(json))
}

/// 将 `toml::Value` 转为 `serde_json::Value`。
fn toml_to_json(v: toml::Value) -> serde_json::Value {
    match v {
        toml::Value::String(s) => serde_json::Value::String(s),
        toml::Value::Integer(i) => serde_json::Value::Number(serde_json::Number::from(i)),
        toml::Value::Float(f) => serde_json::Number::from_f64(f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        toml::Value::Boolean(b) => serde_json::Value::Bool(b),
        toml::Value::Datetime(d) => serde_json::Value::String(d.to_string()),
        toml::Value::Array(arr) => {
            serde_json::Value::Array(arr.into_iter().map(toml_to_json).collect())
        }
        toml::Value::Table(tbl) => {
            let mut map = serde_json::Map::with_capacity(tbl.len());
            for (k, v) in tbl {
                map.insert(k, toml_to_json(v));
            }
            serde_json::Value::Object(map)
        }
    }
}

/// 构造 6 层标准来源的元信息（不含 plugin 层）。
///
/// `config_dir` 为项目 `.alfred/` 目录；`user_config` 为 `~/.alfred/config.toml`。
pub fn standard_sources(config_dir: &Path, user_config: Option<&Path>) -> Vec<ConfigSource> {
    let user_path = user_config.map(|p| p.to_path_buf());
    let project_path = config_dir.join("config.toml");
    let local_path = config_dir.join("config.local.toml");

    vec![
        ConfigSource::new("defaults", priority::DEFAULTS, None, true),
        ConfigSource::new("user", priority::USER, user_path, true),
        ConfigSource::new("project", priority::PROJECT, Some(project_path), false),
        ConfigSource::new("local", priority::LOCAL, Some(local_path), false),
        ConfigSource::new("env", priority::ENV, None, true),
        ConfigSource::new("cli", priority::CLI, None, true),
    ]
}