//! 依赖图构建 — 扫描 Cargo.toml / package.json

use std::path::{Path, PathBuf};

use alfred_core::{DepEdge, DepGraph, DepKind, DepNode};
use alfred_proto::PerceptionError;

/// 构建 `cwd` 目录及其子目录的依赖图。
///
/// - Cargo.toml：crate 名 + `[dependencies]` / `[dev-dependencies]`
/// - package.json：包名 + `dependencies` / `devDependencies`
pub(crate) fn build_dependency_graph(cwd: &Path) -> Result<DepGraph, PerceptionError> {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let manifests = find_manifests(cwd);

    for manifest in &manifests {
        if let Some((pkg_id, pkg_label, pkg_kind, deps)) = parse_manifest(manifest) {
            nodes.push(DepNode {
                id: pkg_id.clone(),
                label: pkg_label,
                kind: pkg_kind,
            });
            for (dep_name, kind) in deps {
                // 避免重复节点
                if !nodes.iter().any(|n| n.id == dep_name) {
                    nodes.push(DepNode {
                        id: dep_name.clone(),
                        label: dep_name.clone(),
                        kind: "dependency".to_string(),
                    });
                }
                edges.push(DepEdge {
                    from: pkg_id.clone(),
                    to: dep_name,
                    kind,
                });
            }
        }
    }

    Ok(DepGraph { nodes, edges })
}

fn find_manifests(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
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
            // 跳过隐藏目录与常见的非源目录
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            walk(&path, out);
        } else if let Some(fname) = path.file_name().and_then(|n| n.to_str()) {
            if fname == "Cargo.toml" || fname == "package.json" {
                out.push(path);
            }
        }
    }
}

/// 解析 manifest，返回 (pkg_id, pkg_label, pkg_kind, [(dep_name, dep_kind)])
fn parse_manifest(path: &Path) -> Option<(String, String, String, Vec<(String, DepKind)>)> {
    let content = std::fs::read_to_string(path).ok()?;
    let fname = path.file_name()?.to_str()?;
    match fname {
        "Cargo.toml" => parse_cargo_toml(path, &content),
        "package.json" => parse_package_json(path, &content),
        _ => None,
    }
}

fn parse_cargo_toml(
    path: &Path,
    content: &str,
) -> Option<(String, String, String, Vec<(String, DepKind)>)> {
    let value: toml::Value = toml::from_str(content).ok()?;
    let pkg = value.get("package")?;
    let name = pkg.get("name")?.as_str()?.to_string();

    // crate id 用相对路径 + name 以避免多 workspace 同名 crate 冲突
    let id = format!("cargo:{}:{}", path.display(), name);
    let mut deps = Vec::new();

    if let Some(deps_table) = value.get("dependencies").and_then(|v| v.as_table()) {
        for k in deps_table.keys() {
            deps.push((k.clone(), DepKind::Depends));
        }
    }
    if let Some(dev_table) = value.get("dev-dependencies").and_then(|v| v.as_table()) {
        for k in dev_table.keys() {
            deps.push((k.clone(), DepKind::DevDepends));
        }
    }

    Some((id, name, "cargo".to_string(), deps))
}

fn parse_package_json(
    path: &Path,
    content: &str,
) -> Option<(String, String, String, Vec<(String, DepKind)>)> {
    let value: serde_json::Value = serde_json::from_str(content).ok()?;
    let name = value.get("name")?.as_str()?.to_string();
    let id = format!("npm:{}:{}", path.display(), name);
    let mut deps = Vec::new();

    if let Some(obj) = value.get("dependencies").and_then(|v| v.as_object()) {
        for k in obj.keys() {
            deps.push((k.clone(), DepKind::Depends));
        }
    }
    if let Some(obj) = value.get("devDependencies").and_then(|v| v.as_object()) {
        for k in obj.keys() {
            deps.push((k.clone(), DepKind::DevDepends));
        }
    }

    Some((id, name, "npm".to_string(), deps))
}