//! 项目结构树 — 递归目录扫描

use std::path::{Path, PathBuf};

use alfred_core::{ProjectNodeKind, ProjectTree, ProjectTreeNode};
use alfred_proto::PerceptionError;

/// 构建 `cwd` 的项目结构树
pub(crate) fn build_project_tree(cwd: &Path) -> Result<ProjectTree, PerceptionError> {
    if !cwd.exists() {
        return Err(PerceptionError::NotFound(cwd.display().to_string()));
    }
    let name = cwd
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(".")
        .to_string();
    let root = build_node(&name, cwd, true);
    Ok(ProjectTree { root })
}

fn build_node(name: &str, path: &Path, is_root: bool) -> ProjectTreeNode {
    if path.is_dir() {
        let mut children = Vec::new();
        if let Ok(entries) = std::fs::read_dir(path) {
            let mut items: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            items.sort();
            for child in items {
                let cname = child
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                if cname.is_empty() {
                    continue;
                }
                // 跳过隐藏 / 构建产物目录
                if child.is_dir() {
                    if cname.starts_with('.')
                        || cname == "target"
                        || cname == "node_modules"
                        || (is_root && (cname == ".git" || cname == ".vscode"))
                    {
                        continue;
                    }
                }
                if child.is_file() && cname.starts_with('.') {
                    continue;
                }
                children.push(build_node(&cname, &child, false));
            }
        }
        // 模块目录（含 mod.rs 或 lib.rs / main.rs）标记为 Module
        let kind = if is_module_dir(path) {
            ProjectNodeKind::Module
        } else {
            ProjectNodeKind::Directory
        };
        ProjectTreeNode {
            name: name.to_string(),
            kind,
            children,
        }
    } else {
        ProjectTreeNode {
            name: name.to_string(),
            kind: ProjectNodeKind::File,
            children: Vec::new(),
        }
    }
}

fn is_module_dir(path: &Path) -> bool {
    ["mod.rs", "lib.rs", "main.rs"]
        .iter()
        .any(|f| path.join(f).is_file())
}

/// 收集目录下所有 Rust 源文件（用于符号索引）
pub(crate) fn collect_source_files(root: &Path) -> Result<Vec<PathBuf>, PerceptionError> {
    if !root.exists() {
        return Err(PerceptionError::NotFound(root.display().to_string()));
    }
    let mut out = Vec::new();
    collect_sources(root, &mut out);
    Ok(out)
}

fn collect_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            collect_sources(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}