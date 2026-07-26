//! notify 热重载（ARCHITECTURE §5.8）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::Mutex;
use tracing::warn;

use crate::ConfigValue;

/// 文件变更回调。
pub type ReloadFn = Arc<dyn Fn() + Send + Sync>;

/// 封装 `notify::RecommendedWatcher`，监听一组配置文件并触发回调。
///
/// `internal_writes` 标志由 engine 设置，防止本引擎写盘触发回环重载。
pub struct ConfigWatcher {
    _watcher: Option<RecommendedWatcher>,
    watched_paths: Vec<PathBuf>,
}

impl ConfigWatcher {
    /// 启动 watcher。`paths` 为需要监听的文件列表（缺失文件会被跳过）。
    /// `internal_flag` 共享 `AtomicBool`，engine 写盘前置位以抑制回环。
    pub fn start(
        paths: &[PathBuf],
        reload: ReloadFn,
        internal_flag: Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        let watched: Vec<PathBuf> = paths
            .iter()
            .filter(|p| p.exists())
            .cloned()
            .collect();

        let mut watcher: Option<RecommendedWatcher> = None;

        if !watched.is_empty() {
            // notify 回调：捕获事件路径，过滤 internal_writes 后触发 reload。
            let reload_clone = reload.clone();
            let cb = move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res {
                    if !matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)) {
                        return;
                    }
                    // internal_writes 置位期间忽略，防回环。
                    if internal_flag.load(std::sync::atomic::Ordering::SeqCst) {
                        return;
                    }
                    reload_clone();
                }
            };

            match RecommendedWatcher::new(
                cb,
                notify::Config::default(),
            ) {
                Ok(mut w) => {
                    for p in &watched {
                        let parent = if p.is_file() {
                            p.parent().unwrap_or(Path::new(".")).to_path_buf()
                        } else {
                            p.clone()
                        };
                        if let Err(e) = w.watch(&parent, RecursiveMode::NonRecursive) {
                            warn!(error = %e, path = %parent.display(), "config watch failed");
                        }
                    }
                    watcher = Some(w);
                }
                Err(e) => {
                    warn!(error = %e, "notify watcher init failed; hot reload disabled");
                }
            }
        }

        Self { _watcher: watcher, watched_paths: watched }
    }

    /// 当前正在监听的文件路径（供测试断言）。
    pub fn watched_paths(&self) -> &[PathBuf] {
        &self.watched_paths
    }
}

/// 共享回调列表（engine 持有，watcher 触发后遍历通知）。
pub type WatcherMap = Mutex<std::collections::HashMap<String, Vec<Arc<dyn Fn(ConfigValue) + Send + Sync>>>>;