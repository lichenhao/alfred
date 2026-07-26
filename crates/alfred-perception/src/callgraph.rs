//! 调用图 — 简化实现：扫描函数定义，并在函数体内搜索函数调用
//!
//! 函数体范围通过花括号匹配近似确定（Wave 2 简化方案）。

use std::path::{Path, PathBuf};

use regex::Regex;

use alfred_core::{CallEdge, CallGraph, CallNode};
use alfred_proto::PerceptionError;

struct FnDef {
    name: String,
    body: String,
}

/// 构建 `cwd` 下所有 Rust 源文件的调用图
pub(crate) fn build_call_graph(cwd: &Path) -> Result<CallGraph, PerceptionError> {
    let files = collect_rust_files(cwd);
    let mut all_defs: Vec<FnDef> = Vec::new();

    for f in &files {
        let Ok(content) = std::fs::read_to_string(f) else {
            continue;
        };
        for def in extract_functions(&content) {
            all_defs.push(def);
        }
    }

    // 已知函数名集合（用于过滤误报调用）
    let known: std::collections::HashSet<&str> =
        all_defs.iter().map(|d| d.name.as_str()).collect();

    let mut nodes: Vec<CallNode> = all_defs
        .iter()
        .map(|d| CallNode {
            id: d.name.clone(),
            label: d.name.clone(),
        })
        .collect();
    let mut edges = Vec::new();

    let call_re = Regex::new(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*\(").expect("call regex");
    for caller in &all_defs {
        for cap in call_re.captures_iter(&caller.body) {
            let callee = cap.get(1).unwrap().as_str();
            // 控制流关键字不是函数调用
            if is_keyword(callee) {
                continue;
            }
            // 仅记录已知函数间的调用（简化：避免噪声）
            if !known.contains(callee) {
                continue;
            }
            if callee == caller.name {
                continue; // 跳过自递归边以减少噪声
            }
            edges.push(CallEdge {
                caller: caller.name.clone(),
                callee: callee.to_string(),
            });
        }
    }

    // 去重 nodes（同名函数合并）
    nodes.sort_by(|a, b| a.id.cmp(&b.id));
    nodes.dedup_by(|a, b| a.id == b.id);

    // 去重 edges
    edges.sort_by(|a, b| {
        a.caller
            .cmp(&b.caller)
            .then_with(|| a.callee.cmp(&b.callee))
    });
    edges.dedup_by(|a, b| a.caller == b.caller && a.callee == b.callee);

    Ok(CallGraph { nodes, edges })
}

fn collect_rust_files(root: &Path) -> Vec<PathBuf> {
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
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            walk(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn extract_functions(content: &str) -> Vec<FnDef> {
    let re = Regex::new(
        r"\b(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
    )
    .expect("fn regex");

    let chars: Vec<char> = content.chars().collect();
    let mut defs = Vec::new();

    for cap in re.captures_iter(content) {
        let name = cap.name("name").unwrap().as_str().to_string();
        // 找到 `(` 之后第一个 `{` 作为函数体起点
        let match_end = cap.get(0).unwrap().end();
        let mut i = match_end;
        // 跳过参数列表与返回类型直到 `{`
        while i < chars.len() && chars[i] != '{' {
            i += 1;
        }
        if i >= chars.len() {
            continue;
        }
        let body = match_brace(&chars, i);
        defs.push(FnDef { name, body });
    }

    defs
}

/// 从 `{` 位置开始匹配到对应的 `}`，返回内部内容（不含外层花括号）
fn match_brace(chars: &[char], start: usize) -> String {
    let mut depth = 0i32;
    let mut buf = String::new();
    let mut i = start;
    while i < chars.len() {
        let c = chars[i];
        if c == '{' {
            depth += 1;
            if depth > 1 {
                buf.push(c);
            }
        } else if c == '}' {
            depth -= 1;
            if depth == 0 {
                break;
            }
            buf.push(c);
        } else if depth > 0 {
            buf.push(c);
        }
        i += 1;
    }
    buf
}

fn is_keyword(s: &str) -> bool {
    matches!(
        s,
        "if" | "while"
            | "for"
            | "match"
            | "return"
            | "let"
            | "fn"
            | "struct"
            | "enum"
            | "trait"
            | "impl"
            | "pub"
            | "use"
            | "mod"
            | "async"
            | "await"
            | "move"
            | "unsafe"
            | "loop"
            | "break"
            | "continue"
            | "as"
            | "in"
            | "ref"
            | "where"
            | "dyn"
            | "const"
            | "static"
            | "type"
            | "mut"
            | "else"
            | "Some"
            | "None"
            | "Ok"
            | "Err"
            | "true"
            | "false"
            | "vec"
            | "print"
            | "println"
            | "eprintln"
            | "format"
            | "panic"
    )
}