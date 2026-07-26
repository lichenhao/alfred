//! 插件 manifest 解析 — plugin.toml

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 插件 manifest（plugin.toml 的反序列化目标）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginManifest {
    pub plugin: PluginSection,
    #[serde(default)]
    pub permissions: PermissionsSection,
    #[serde(default)]
    pub config: HashMap<String, ConfigField>,
    #[serde(default)]
    pub checks: ChecksSection,
}

/// `[plugin]` 段
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginSection {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub min_alfred: String,
    #[serde(default)]
    pub description: String,
}

/// `[permissions]` 段
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PermissionsSection {
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub exec: Vec<String>,
    #[serde(default)]
    pub net: Vec<String>,
}

/// `[config]` 字段定义
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConfigField {
    #[serde(default)]
    pub default: serde_json::Value,
    #[serde(default = "default_type_string")]
    pub r#type: String,
    #[serde(default)]
    pub description: String,
}

fn default_type_string() -> String {
    "string".to_string()
}

/// `[[checks.custom]]` 段
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ChecksSection {
    #[serde(default)]
    pub custom: Vec<CustomCheck>,
}

/// 自定义验收检查
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CustomCheck {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub deterministic: bool,
}

impl PluginManifest {
    /// 从 TOML 字符串解析
    pub fn parse(toml_str: &str) -> Result<Self, PluginManifestError> {
        toml::from_str(toml_str).map_err(|e| PluginManifestError::ParseError(e.to_string()))
    }

    /// 从文件路径加载
    pub fn load_file(path: &std::path::Path) -> Result<Self, PluginManifestError> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| PluginManifestError::IoError(e.to_string()))?;
        Self::parse(&content)
    }

    /// 验证 manifest 完整性
    pub fn validate(&self) -> Result<(), PluginManifestError> {
        if self.plugin.name.is_empty() {
            return Err(PluginManifestError::Invalid("plugin.name is empty".to_string()));
        }
        if self.plugin.version.is_empty() {
            return Err(PluginManifestError::Invalid("plugin.version is empty".to_string()));
        }
        // 检查 name 是否合法（仅字母数字-下划线-连字符）
        let valid = self.plugin.name.chars().all(|c| {
            c.is_alphanumeric() || c == '-' || c == '_'
        });
        if !valid {
            return Err(PluginManifestError::Invalid(format!(
                "plugin.name '{}' contains invalid characters", self.plugin.name
            )));
        }
        Ok(())
    }
}

/// manifest 解析错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum PluginManifestError {
    #[error("parse error: {0}")]
    ParseError(String),
    #[error("io error: {0}")]
    IoError(String),
    #[error("invalid manifest: {0}")]
    Invalid(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_minimal_manifest() {
        let toml = r#"
[plugin]
name = "my-plugin"
version = "0.1.0"
"#;
        let manifest = PluginManifest::parse(toml).unwrap();
        assert_eq!(manifest.plugin.name, "my-plugin");
        assert_eq!(manifest.plugin.version, "0.1.0");
        assert!(manifest.permissions.read.is_empty());
    }

    #[test]
    fn test_parse_full_manifest() {
        let toml = r#"
[plugin]
name = "my-plugin"
version = "0.1.0"
min_alfred = "0.1.0"
description = "A test plugin"

[permissions]
read = ["./data/**"]
exec = ["my_tool_cli"]
net = ["api.example.com"]

[config]
my_setting = { default = "foo", type = "string" }

[[checks.custom]]
name = "my_lint"
command = "my_linter --check"
deterministic = true
"#;
        let manifest = PluginManifest::parse(toml).unwrap();
        assert_eq!(manifest.plugin.name, "my-plugin");
        assert_eq!(manifest.permissions.read, vec!["./data/**"]);
        assert_eq!(manifest.permissions.exec, vec!["my_tool_cli"]);
        assert_eq!(manifest.permissions.net, vec!["api.example.com"]);
        assert_eq!(manifest.checks.custom.len(), 1);
        assert_eq!(manifest.checks.custom[0].name, "my_lint");
        assert!(manifest.checks.custom[0].deterministic);
    }

    #[test]
    fn test_validate_empty_name() {
        let manifest = PluginManifest {
            plugin: PluginSection {
                name: "".to_string(),
                version: "0.1.0".to_string(),
                min_alfred: String::new(),
                description: String::new(),
            },
            permissions: PermissionsSection::default(),
            config: HashMap::new(),
            checks: ChecksSection::default(),
        };
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn test_validate_invalid_name() {
        let manifest = PluginManifest {
            plugin: PluginSection {
                name: "my plugin!".to_string(),
                version: "0.1.0".to_string(),
                min_alfred: String::new(),
                description: String::new(),
            },
            permissions: PermissionsSection::default(),
            config: HashMap::new(),
            checks: ChecksSection::default(),
        };
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn test_validate_valid() {
        let manifest = PluginManifest {
            plugin: PluginSection {
                name: "my-plugin".to_string(),
                version: "0.1.0".to_string(),
                min_alfred: String::new(),
                description: String::new(),
            },
            permissions: PermissionsSection::default(),
            config: HashMap::new(),
            checks: ChecksSection::default(),
        };
        assert!(manifest.validate().is_ok());
    }
}