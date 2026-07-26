//! 配置错误类型（ARCHITECTURE §5）。

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config file IO error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("config parse error at {path}: {source}")]
    Parse {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    #[error("config key not found: {key}")]
    NotFound { key: String },

    #[error("config type mismatch for key {key}: {detail}")]
    TypeMismatch { key: String, detail: String },

    #[error("config merge error: {0}")]
    Merge(String),

    #[error("config migration error: {0}")]
    Migration(String),

    #[error("config write error at {path}: {source}")]
    Write {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("config serialize error: {0}")]
    Serialize(String),
}

impl ConfigError {
    pub fn merge(msg: impl Into<String>) -> Self {
        Self::Merge(msg.into())
    }
    pub fn migration(msg: impl Into<String>) -> Self {
        Self::Migration(msg.into())
    }
    pub fn serialize(msg: impl Into<String>) -> Self {
        Self::Serialize(msg.into())
    }
}