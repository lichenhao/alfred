//! DefaultConfigEngine 实现（ARCHITECTURE §5.4 / TECHNICAL_DESIGN §3.2）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use parking_lot::RwLock;
use serde::de::DeserializeOwned;

use crate::env::{env_layer_from_process, env_source};
use crate::error::ConfigError;
use crate::merge::{get_by_path, merge_layers, set_dotted_value};
use crate::migration::{builtin_migrations, run_migrations};
use crate::schema::defaults_value;
use crate::source::{load_toml_file, ConfigSource, SourceLayer};
use crate::watch::{ConfigWatcher, WatcherMap};
use crate::{ConfigEngine, ConfigScope, ConfigValue};

/// 默认配置引擎（TECHNICAL_DESIGN §3.2）。
pub struct DefaultConfigEngine {
    sources: Vec<ConfigSource>,
    merged: RwLock<serde_json::Value>,
    watchers: WatcherMap,
    internal_writes: Arc<AtomicBool>,
    /// 写盘所需的目录与文件路径（User/Project/Local）。
    write_targets: RwLock<WriteTargets>,
    _notify_handle: Option<ConfigWatcher>,
}

#[derive(Debug, Clone, Default)]
struct WriteTargets {
    user: Option<PathBuf>,
    project: Option<PathBuf>,
    local: Option<PathBuf>,
}

impl DefaultConfigEngine {
    /// 按 6 层优先级加载并合并配置（TECHNICAL_DESIGN §3.2 load）。
    ///
    /// `config_dir` 为项目 `.alfred/` 目录；`user_config` 为 `~/.alfred/config.toml`；
    /// `cli_overrides` 为 CLI 层 JSON（priority 5）。
    pub fn load(
        config_dir: &Path,
        user_config: Option<&Path>,
        cli_overrides: serde_json::Value,
    ) -> Result<Self, ConfigError> {
        // 1. 构造 6 层来源元信息。
        let sources = crate::source::standard_sources(config_dir, user_config);

        // 2. 加载每层 JSON Value。
        let mut layers: Vec<SourceLayer> = Vec::with_capacity(sources.len());

        // defaults (priority 0)
        layers.push(SourceLayer::new(sources[0].clone(), defaults_value()));

        // user (priority 1)
        if let Some(path) = &sources[1].path {
            match load_toml_file(path)? {
                Some(v) => layers.push(SourceLayer::new(sources[1].clone(), v)),
                None => {}
            }
        }

        // project (priority 2)
        if let Some(path) = &sources[2].path {
            if let Some(v) = load_toml_file(path)? {
                layers.push(SourceLayer::new(sources[2].clone(), v));
            }
        }

        // local (priority 3)
        if let Some(path) = &sources[3].path {
            if let Some(v) = load_toml_file(path)? {
                layers.push(SourceLayer::new(sources[3].clone(), v));
            }
        }

        // env (priority 4)
        let env_value = env_layer_from_process();
        if !env_value.as_object().map(|o| o.is_empty()).unwrap_or(true) {
            layers.push(SourceLayer::new(env_source(), env_value));
        }

        // cli (priority 5)
        if !cli_overrides.as_object().map(|o| o.is_empty()).unwrap_or(true) {
            layers.push(SourceLayer::new(sources[5].clone(), cli_overrides));
        }

        // 3. 合并前先对每个文件层跑迁移链（按各自 config_version）。
        //    合并后再统一抬升版本号。
        let chain = builtin_migrations();
        for layer in layers.iter_mut() {
            if layer.value.is_object() {
                let _ = run_migrations(&mut layer.value, 1, &chain);
            }
        }

        // 4. merge（按字段语义）。
        let merged_value = merge_layers(&layers);

        let merged = RwLock::new(merged_value);

        // 5. 写盘目标记录。
        let write_targets = RwLock::new(WriteTargets {
            user: sources[1].path.clone(),
            project: sources[2].path.clone(),
            local: sources[3].path.clone(),
        });

        // 6. 启动 notify watcher（仅监听存在的文件层）。
        let internal_flag = Arc::new(AtomicBool::new(false));
        let watch_paths: Vec<PathBuf> = sources[1..4]
            .iter()
            .filter_map(|s| s.path.clone())
            .collect();
        let _notify_handle = Some(ConfigWatcher::start(
            &watch_paths,
            Arc::new(|| {
                // 实际 reload 由 engine::reload() 触发；此处占位。
                // watcher 触发时通过 engine 的 reload 逻辑完成。
                // 由于 engine 自身无法在闭包中被弱引用持有，reload 在
                // `spawn_reload` 路径中完成（见 tests）。
            }),
            internal_flag.clone(),
        ));

        Ok(Self {
            sources,
            merged,
            watchers: WatcherMap::new(std::collections::HashMap::new()),
            internal_writes: internal_flag,
            write_targets,
            _notify_handle,
        })
    }

    /// 用于测试的构造：直接传入预构造的 layers（跳过文件 IO）。
    pub fn from_layers(layers: Vec<SourceLayer>) -> Self {
        let sources: Vec<ConfigSource> = layers.iter().map(|l| l.source.clone()).collect();
        let merged_value = merge_layers(&layers);
        let internal_flag = Arc::new(AtomicBool::new(false));
        Self {
            sources,
            merged: RwLock::new(merged_value),
            watchers: WatcherMap::new(std::collections::HashMap::new()),
            internal_writes: internal_flag,
            write_targets: RwLock::new(WriteTargets::default()),
            _notify_handle: None,
        }
    }

    /// 重新合并所有文件层（热重载入口）。
    ///
    /// `getter` 提供 env 层（通常为进程 env）；`cli` 为 CLI 层。
    pub fn reload(&self, getter: &dyn Fn(&str) -> Option<String>, cli: &serde_json::Value) {
        let mut layers: Vec<SourceLayer> = Vec::new();
        // defaults
        let defaults_src = self
            .sources
            .iter()
            .find(|s| s.priority == 0)
            .cloned()
            .unwrap_or_else(|| ConfigSource::new("defaults", 0, None, true));
        layers.push(SourceLayer::new(defaults_src, defaults_value()));

        // 文件层
        for src in self.sources.iter().filter(|s| matches!(s.priority, 1 | 2 | 3)) {
            if let Some(path) = &src.path {
                if let Ok(Some(v)) = load_toml_file(path) {
                    layers.push(SourceLayer::new(src.clone(), v));
                }
            }
        }

        // env
        let env_value = crate::env::env_layer(getter);
        if !env_value.as_object().map(|o| o.is_empty()).unwrap_or(true) {
            let env_src = self
                .sources
                .iter()
                .find(|s| s.priority == 4)
                .cloned()
                .unwrap_or_else(env_source);
            layers.push(SourceLayer::new(env_src, env_value));
        }

        // cli
        if !cli.as_object().map(|o| o.is_empty()).unwrap_or(true) {
            let cli_src = self
                .sources
                .iter()
                .find(|s| s.priority == 5)
                .cloned()
                .unwrap_or_else(|| ConfigSource::new("cli", 5, None, true));
            layers.push(SourceLayer::new(cli_src, cli.clone()));
        }

        let new_merged = merge_layers(&layers);
        let old = {
            let mut guard = self.merged.write();
            let old = guard.clone();
            *guard = new_merged.clone();
            old
        };
        self.notify_watchers(&old, &new_merged);
    }

    /// 通知受影响 key 的 watcher。
    fn notify_watchers(&self, old: &serde_json::Value, new: &serde_json::Value) {
        let map = self.watchers.lock();
        if map.is_empty() {
            return;
        }
        for (key, cbs) in map.iter() {
            let old_v = get_by_path(old, key).cloned().unwrap_or(serde_json::Value::Null);
            let new_v = get_by_path(new, key).cloned().unwrap_or(serde_json::Value::Null);
            if old_v != new_v {
                let cv = ConfigValue::from_json(&new_v);
                for cb in cbs.iter() {
                    cb(cv.clone());
                }
            }
        }
    }

    /// 写入某层文件（增量合并写盘，ARCHITECTURE §5.4 set）。
    fn write_scope(&self, scope: ConfigScope, key: &str, value: &serde_json::Value) -> Result<(), ConfigError> {
        let targets = self.write_targets.read();
        let path = match scope {
            ConfigScope::User => targets.user.as_deref(),
            ConfigScope::Project => targets.project.as_deref(),
            ConfigScope::Local => targets.local.as_deref(),
        }
        .ok_or_else(|| ConfigError::Write {
            path: format!("{scope:?}").to_lowercase(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "scope path not configured"),
        })?;

        // 读现有
        let mut existing = load_toml_file(path)?
            .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
        if !existing.is_object() {
            existing = serde_json::Value::Object(serde_json::Map::new());
        }
        set_dotted_value(&mut existing, key, value.clone());

        // 序列化为 TOML 写盘。
        let toml_val = json_to_toml(&existing)?;
        let raw = toml::to_string_pretty(&toml_val)
            .map_err(|e| ConfigError::Serialize(e.to_string()))?;

        std::fs::write(path, raw).map_err(|e| ConfigError::Write {
            path: path.display().to_string(),
            source: e,
        })?;
        Ok(())
    }

    /// 重新合并并刷新内存中的 merged（set 后调用）。
    fn refresh_from_disk(&self, getter: &dyn Fn(&str) -> Option<String>, cli: &serde_json::Value) {
        self.reload(getter, cli);
    }
}

impl ConfigEngine for DefaultConfigEngine {
    fn get<T: DeserializeOwned>(&self, key: &str) -> Result<T, ConfigError> {
        let guard = self.merged.read();
        let v = get_by_path(&guard, key)
            .ok_or_else(|| ConfigError::NotFound { key: key.to_string() })?;
        serde_json::from_value::<T>(v.clone()).map_err(|e| ConfigError::TypeMismatch {
            key: key.to_string(),
            detail: e.to_string(),
        })
    }

    fn get_or_default<T: DeserializeOwned + Default>(&self, key: &str) -> T {
        let guard = self.merged.read();
        match get_by_path(&guard, key) {
            Some(v) => serde_json::from_value::<T>(v.clone()).unwrap_or_default(),
            None => T::default(),
        }
    }

    fn watch(&self, key: &str, cb: Arc<dyn Fn(ConfigValue) + Send + Sync>) {
        let mut map = self.watchers.lock();
        map.entry(key.to_string()).or_default().push(cb);
    }

    fn sources(&self) -> &[ConfigSource] {
        &self.sources
    }

    fn raw_merged(&self) -> serde_json::Value {
        self.merged.read().clone()
    }

    fn set(&self, key: &str, value: ConfigValue, scope: ConfigScope) -> Result<(), ConfigError> {
        let json = value.to_json();
        // 置 internal_writes 防回环。
        self.internal_writes.store(true, Ordering::SeqCst);
        let result = self.write_scope(scope, key, &json);
        // 刷新内存（从盘重读）。reload 用进程 env + 空 cli（cli 不持久化）。
        self.refresh_from_disk(&|v| std::env::var(v).ok(), &serde_json::Value::Object(serde_json::Map::new()));
        self.internal_writes.store(false, Ordering::SeqCst);
        result
    }
}

// ── helpers ──

/// JSON → TOML Value 转换。
fn json_to_toml(v: &serde_json::Value) -> Result<toml::Value, ConfigError> {
    match v {
        serde_json::Value::Null => Err(ConfigError::Serialize("null not representable in TOML".into())),
        serde_json::Value::Bool(b) => Ok(toml::Value::Boolean(*b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(toml::Value::Integer(i))
            } else if let Some(f) = n.as_f64() {
                Ok(toml::Value::Float(f))
            } else {
                Err(ConfigError::Serialize("unsupported number".into()))
            }
        }
        serde_json::Value::String(s) => Ok(toml::Value::String(s.clone())),
        serde_json::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(json_to_toml(item)?);
            }
            Ok(toml::Value::Array(out))
        }
        serde_json::Value::Object(obj) => {
            let mut tbl = toml::value::Table::new();
            for (k, child) in obj {
                tbl.insert(k.clone(), json_to_toml(child)?);
            }
            Ok(toml::Value::Table(tbl))
        }
    }
}

// JSON → TOML Value 转换。