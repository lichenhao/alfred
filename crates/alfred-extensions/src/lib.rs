//! alfred-extensions — 插件包加载器
//!
//! 插件 manifest 解析 + 声明式 tool/command/skill/mcp/check 加载 + 热加载/卸载

pub mod manifest;
pub mod loader;
pub mod import_cc;

pub use manifest::{PluginManifest, PluginSection, PermissionsSection, ConfigField, ChecksSection, CustomCheck};
pub use loader::{PluginLoader, LoadedPlugin};
pub use import_cc::import_claude_code;