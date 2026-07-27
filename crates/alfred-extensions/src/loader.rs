//! 插件加载器 — 加载插件目录 + 热加载/卸载

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::RwLock;
use tracing::{info, warn};

use crate::manifest::{PluginManifest, CustomCheck};

/// 已加载的插件
#[derive(Debug, Clone)]
pub struct LoadedPlugin {
    pub manifest: PluginManifest,
    pub root_path: PathBuf,
    pub tools_dir: Option<PathBuf>,
    pub commands_dir: Option<PathBuf>,
    pub skills_dir: Option<PathBuf>,
    pub mcp_config: Option<PathBuf>,
    pub prompts_dir: Option<PathBuf>,
}

impl LoadedPlugin {
    /// 从插件目录加载
    pub fn load(root: &Path) -> Result<Self, PluginLoadError> {
        let manifest_path = root.join("plugin.toml");
        let manifest = PluginManifest::load_file(&manifest_path)
            .map_err(|e| PluginLoadError::ManifestError(e.to_string()))?;

        manifest.validate()
            .map_err(|e| PluginLoadError::ManifestError(e.to_string()))?;

        let tools_dir = check_dir(root, "tools");
        let commands_dir = check_dir(root, "commands");
        let skills_dir = check_dir(root, "skills");
        let prompts_dir = check_dir(root, "prompts");

        let mcp_config = {
            let p = root.join("mcp.json");
            if p.exists() { Some(p) } else { None }
        };

        Ok(Self {
            manifest,
            root_path: root.to_path_buf(),
            tools_dir,
            commands_dir,
            skills_dir,
            mcp_config,
            prompts_dir,
        })
    }

    /// 列出所有声明式 tool 定义文件
    pub fn list_tool_defs(&self) -> Vec<PathBuf> {
        if let Some(dir) = &self.tools_dir {
            if let Ok(entries) = std::fs::read_dir(dir) {
                return entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false))
                    .collect();
            }
        }
        vec![]
    }

    /// 列出所有 slash command 文件
    pub fn list_commands(&self) -> Vec<PathBuf> {
        if let Some(dir) = &self.commands_dir {
            if let Ok(entries) = std::fs::read_dir(dir) {
                return entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.extension().map(|e| e == "md").unwrap_or(false))
                    .collect();
            }
        }
        vec![]
    }

    /// 列出所有 skill 文件
    pub fn list_skills(&self) -> Vec<PathBuf> {
        if let Some(dir) = &self.skills_dir {
            if let Ok(entries) = std::fs::read_dir(dir) {
                return entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name().map(|n| n == "SKILL.md").unwrap_or(false)
                    })
                    .collect();
            }
        }
        vec![]
    }

    /// 获取自定义检查
    pub fn custom_checks(&self) -> &[CustomCheck] {
        &self.manifest.checks.custom
    }
}

fn check_dir(root: &Path, name: &str) -> Option<PathBuf> {
    let p = root.join(name);
    if p.is_dir() { Some(p) } else { None }
}

/// 插件加载错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum PluginLoadError {
    #[error("manifest error: {0}")]
    ManifestError(String),
    #[error("io error: {0}")]
    IoError(String),
}

/// 插件加载器 — 管理多插件注册 + 热加载/卸载
pub struct PluginLoader {
    plugins: Arc<RwLock<Vec<LoadedPlugin>>>,
    watch_handles: Arc<RwLock<Vec<PathBuf>>>,
    /// 活跃的 watcher 实例（防止被 drop）
    watchers: Arc<RwLock<Vec<Box<dyn std::any::Any + Send + Sync>>>>,
}

impl PluginLoader {
    pub fn new() -> Self {
        Self {
            plugins: Arc::new(RwLock::new(Vec::new())),
            watch_handles: Arc::new(RwLock::new(Vec::new())),
            watchers: Arc::new(RwLock::new(Vec::new())),
        }
    }

    /// 加载单个插件目录
    pub fn load(&self, path: &Path) -> Result<String, PluginLoadError> {
        let plugin = LoadedPlugin::load(path)?;
        let name = plugin.manifest.plugin.name.clone();
        info!("loaded plugin: {} from {}", name, path.display());

        let mut plugins = self.plugins.write();
        // 检查重名
        if plugins.iter().any(|p| p.manifest.plugin.name == name) {
            warn!("plugin '{}' already loaded, replacing", name);
            plugins.retain(|p| p.manifest.plugin.name != name);
        }
        plugins.push(plugin);
        Ok(name)
    }

    /// 从 plugins 目录批量加载
    pub fn load_dir(&self, plugins_dir: &Path) -> Result<Vec<String>, PluginLoadError> {
        let mut loaded = Vec::new();
        if let Ok(entries) = std::fs::read_dir(plugins_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.is_dir() && path.join("plugin.toml").exists() {
                    match self.load(&path) {
                        Ok(name) => loaded.push(name),
                        Err(e) => warn!("failed to load plugin at {}: {}", path.display(), e),
                    }
                }
            }
        }
        Ok(loaded)
    }

    /// 卸载插件
    pub fn unload(&self, name: &str) -> bool {
        let mut plugins = self.plugins.write();
        let before = plugins.len();
        plugins.retain(|p| p.manifest.plugin.name != name);
        let removed = plugins.len() < before;
        if removed {
            info!("unloaded plugin: {}", name);
        }
        removed
    }

    /// 列出所有已加载插件
    pub fn list(&self) -> Vec<String> {
        self.plugins.read().iter()
            .map(|p| p.manifest.plugin.name.clone())
            .collect()
    }

    /// 获取插件
    pub fn get(&self, name: &str) -> Option<LoadedPlugin> {
        self.plugins.read().iter()
            .find(|p| p.manifest.plugin.name == name)
            .cloned()
    }

    /// 启动热加载 watcher（监视插件目录变化）
    pub fn start_watch(&self, plugins_dir: &Path) -> Result<(), PluginLoadError> {
        let dir = plugins_dir.to_path_buf();
        let plugins = self.plugins.clone();

        // 使用 notify 的 recommended API
        use notify::{Watcher, RecursiveMode, EventKind};

        let mut watcher = notify::recommended_watcher(move |res: Result<notify::Event, _>| {
            if let Ok(event) = res {
                match event.kind {
                    EventKind::Create(_) | EventKind::Modify(_) => {
                        // 重新扫描受影响的插件
                        if let Ok(entries) = std::fs::read_dir(&dir) {
                            for entry in entries.filter_map(|e| e.ok()) {
                                let path = entry.path();
                                if path.is_dir() && path.join("plugin.toml").exists() {
                                    if let Ok(plugin) = LoadedPlugin::load(&path) {
                                        let name = plugin.manifest.plugin.name.clone();
                                        let mut plugins = plugins.write();
                                        plugins.retain(|p| p.manifest.plugin.name != name);
                                        plugins.push(plugin);
                                        info!("hot-reloaded plugin: {}", name);
                                    }
                                }
                            }
                        }
                    }
                    EventKind::Remove(_) => {
                        // TODO(简化): 见 issues/P-10（全量重扫，可优化为增量）
                        let mut plugins = plugins.write();
                        plugins.retain(|p| p.root_path.exists());
                    }
                    _ => {}
                }
            }
        }).map_err(|e| PluginLoadError::IoError(e.to_string()))?;

        watcher.watch(plugins_dir, RecursiveMode::Recursive)
            .map_err(|e| PluginLoadError::IoError(e.to_string()))?;

        // 保存 watcher 到结构体（防止被 drop 导致停止监听）
        self.watchers.write().push(Box::new(watcher));

        self.watch_handles.write().push(plugins_dir.to_path_buf());
        Ok(())
    }

    /// 获取所有插件的自定义检查
    pub fn all_custom_checks(&self) -> Vec<CustomCheck> {
        self.plugins.read().iter()
            .flat_map(|p| p.custom_checks().iter().cloned())
            .collect()
    }
}

impl Default for PluginLoader {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn make_test_plugin(dir: &TempDir, name: &str) -> PathBuf {
        let plugin_dir = dir.path().join(name);
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(
            plugin_dir.join("plugin.toml"),
            format!(
                r#"[plugin]
name = "{}"
version = "0.1.0"
"#,
                name
            ),
        ).unwrap();
        plugin_dir
    }

    #[test]
    fn test_load_single_plugin() {
        let dir = TempDir::new().unwrap();
        let plugin_path = make_test_plugin(&dir, "test-plugin");

        let loader = PluginLoader::new();
        let name = loader.load(&plugin_path).unwrap();
        assert_eq!(name, "test-plugin");
        assert_eq!(loader.list().len(), 1);
    }

    #[test]
    fn test_load_dir_multiple_plugins() {
        let dir = TempDir::new().unwrap();
        make_test_plugin(&dir, "plugin-a");
        make_test_plugin(&dir, "plugin-b");

        let loader = PluginLoader::new();
        let loaded = loader.load_dir(dir.path()).unwrap();
        assert_eq!(loaded.len(), 2);
        assert!(loaded.contains(&"plugin-a".to_string()));
        assert!(loaded.contains(&"plugin-b".to_string()));
    }

    #[test]
    fn test_unload_plugin() {
        let dir = TempDir::new().unwrap();
        let plugin_path = make_test_plugin(&dir, "test-plugin");

        let loader = PluginLoader::new();
        loader.load(&plugin_path).unwrap();
        assert_eq!(loader.list().len(), 1);

        assert!(loader.unload("test-plugin"));
        assert_eq!(loader.list().len(), 0);
    }

    #[test]
    fn test_unload_nonexistent() {
        let loader = PluginLoader::new();
        assert!(!loader.unload("nonexistent"));
    }

    #[test]
    fn test_get_plugin() {
        let dir = TempDir::new().unwrap();
        let plugin_path = make_test_plugin(&dir, "test-plugin");

        let loader = PluginLoader::new();
        loader.load(&plugin_path).unwrap();

        let plugin = loader.get("test-plugin").unwrap();
        assert_eq!(plugin.manifest.plugin.name, "test-plugin");
    }

    #[test]
    fn test_duplicate_load_replaces() {
        let dir = TempDir::new().unwrap();
        let plugin_path = make_test_plugin(&dir, "test-plugin");

        let loader = PluginLoader::new();
        loader.load(&plugin_path).unwrap();
        // 再次加载同名
        loader.load(&plugin_path).unwrap();
        assert_eq!(loader.list().len(), 1);
    }

    #[test]
    fn test_list_tool_defs_empty() {
        let dir = TempDir::new().unwrap();
        let plugin_path = make_test_plugin(&dir, "test-plugin");

        let plugin = LoadedPlugin::load(&plugin_path).unwrap();
        assert!(plugin.list_tool_defs().is_empty());
    }

    #[test]
    fn test_list_tool_defs_with_files() {
        let dir = TempDir::new().unwrap();
        let plugin_path = make_test_plugin(&dir, "test-plugin");

        let tools_dir = plugin_path.join("tools");
        fs::create_dir_all(&tools_dir).unwrap();
        fs::write(tools_dir.join("my_tool.json"), "{}").unwrap();
        fs::write(tools_dir.join("not_tool.txt"), "x").unwrap();

        let plugin = LoadedPlugin::load(&plugin_path).unwrap();
        let tools = plugin.list_tool_defs();
        assert_eq!(tools.len(), 1);
        assert!(tools[0].file_name().unwrap() == "my_tool.json");
    }
}