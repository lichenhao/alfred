//! alfred-config — 统一配置引擎（ARCHITECTURE §5）。
//!
//! 6 层配置来源（defaults → user → project → local → env → cli），
//! 统一 env 注册表、版本化迁移、notify 热重载。

pub mod engine;
pub mod env;
pub mod error;
pub mod merge;
pub mod migration;
pub mod schema;
pub mod source;
pub mod watch;

pub use engine::DefaultConfigEngine;
pub use env::{env_layer, env_layer_from_process, env_source, EnvBinding, ENV_REGISTRY};
pub use error::ConfigError;
pub use merge::{get_by_path, merge_layers, set_dotted_value};
pub use migration::{run_migrations, ConfigMigration};
pub use schema::{
    defaults_value, field_meta, is_sensitive_subtree, FieldMeta, MergeStrategy, FIELD_META,
};
pub use source::{load_toml_file, standard_sources, ConfigSource, SourceLayer};
pub use watch::ConfigWatcher;

// ── 顶层 trait 与枚举（ARCHITECTURE §5.4） ──

use std::path::PathBuf;
use std::sync::Arc;

use serde::de::DeserializeOwned;

/// 配置写入的目标层（ARCHITECTURE §5.4 ConfigScope）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigScope {
    User,
    Project,
    Local,
}

impl ConfigScope {
    pub fn priority(self) -> u32 {
        match self {
            ConfigScope::User => source::priority::USER,
            ConfigScope::Project => source::priority::PROJECT,
            ConfigScope::Local => source::priority::LOCAL,
        }
    }
}

/// 统一配置值（热重载回调传递用，ARCHITECTURE §5.4 ConfigValue）。
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<ConfigValue>),
    Object(std::collections::BTreeMap<String, ConfigValue>),
}

impl ConfigValue {
    pub fn from_json(v: &serde_json::Value) -> Self {
        match v {
            serde_json::Value::Null => ConfigValue::Null,
            serde_json::Value::Bool(b) => ConfigValue::Bool(*b),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    ConfigValue::Int(i)
                } else if let Some(f) = n.as_f64() {
                    ConfigValue::Float(f)
                } else {
                    ConfigValue::Null
                }
            }
            serde_json::Value::String(s) => ConfigValue::String(s.clone()),
            serde_json::Value::Array(arr) => {
                ConfigValue::Array(arr.iter().map(ConfigValue::from_json).collect())
            }
            serde_json::Value::Object(obj) => {
                let mut map = std::collections::BTreeMap::new();
                for (k, child) in obj {
                    map.insert(k.clone(), ConfigValue::from_json(child));
                }
                ConfigValue::Object(map)
            }
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        match self {
            ConfigValue::Null => serde_json::Value::Null,
            ConfigValue::Bool(b) => serde_json::Value::Bool(*b),
            ConfigValue::Int(i) => serde_json::Value::Number((*i).into()),
            ConfigValue::Float(f) => serde_json::Number::from_f64(*f)
                .map(serde_json::Value::Number)
                .unwrap_or(serde_json::Value::Null),
            ConfigValue::String(s) => serde_json::Value::String(s.clone()),
            ConfigValue::Array(arr) => {
                serde_json::Value::Array(arr.iter().map(ConfigValue::to_json).collect())
            }
            ConfigValue::Object(map) => {
                let mut m = serde_json::Map::new();
                for (k, v) in map {
                    m.insert(k.clone(), v.to_json());
                }
                serde_json::Value::Object(m)
            }
        }
    }
}

impl From<&str> for ConfigValue {
    fn from(s: &str) -> Self {
        ConfigValue::String(s.to_string())
    }
}
impl From<String> for ConfigValue {
    fn from(s: String) -> Self {
        ConfigValue::String(s)
    }
}
impl From<bool> for ConfigValue {
    fn from(b: bool) -> Self {
        ConfigValue::Bool(b)
    }
}
impl From<i64> for ConfigValue {
    fn from(i: i64) -> Self {
        ConfigValue::Int(i)
    }
}

/// 配置引擎 trait（ARCHITECTURE §5.4 ConfigEngine）。
pub trait ConfigEngine: Send + Sync {
    /// 获取配置值（唯一消费方式）。
    fn get<T: DeserializeOwned>(&self, key: &str) -> Result<T, ConfigError>;
    /// 获取配置值，缺失或解析失败时返回默认值。
    fn get_or_default<T: DeserializeOwned + Default>(&self, key: &str) -> T;
    /// 监听配置变更（热重载）。
    fn watch(&self, key: &str, cb: Arc<dyn Fn(ConfigValue) + Send + Sync>);
    /// 列出所有来源。
    fn sources(&self) -> &[ConfigSource];
    /// 调试用：查看合并后全量（快照拷贝；trait 签名返回 `&Value` 在
    /// 并发可变引擎下不安全，此处返回 owned 拷贝）。
    fn raw_merged(&self) -> serde_json::Value;
    /// 运行时写入（增量合并写盘）。
    fn set(&self, key: &str, value: ConfigValue, scope: ConfigScope) -> Result<(), ConfigError>;
}

/// 重导出常用路径类型，便于上层引用。
pub type ConfigPath = PathBuf;

/// 重导出 `Arc`，便于上层 trait 对象。
pub type SharedEngine = Arc<dyn ConfigEngine>;