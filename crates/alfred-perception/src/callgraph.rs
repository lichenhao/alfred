//! 调用图 — 基于 tree-sitter AST 的函数调用分析
//!
//! 遍历 AST 找 function_item 节点，在其 body 子树中查找 call_expression，
//! 提取被调用函数名。能识别方法调用（obj.method()）和宏调用。

use std::path::{Path, PathBuf};

use alfred_core::{CallEdge, CallGraph, CallNode};
use alfred_proto::PerceptionError;

/// 构建 `cwd` 下所有 Rust 源文件的调用图
pub(crate) fn build_call_graph(cwd: &Path) -> Result<CallGraph, PerceptionError> {
    let files = collect_rust_files(cwd);
    let mut all_defs: Vec<FnDef> = Vec::new();

    for f in &files {
        let Ok(content) = std::fs::read_to_string(f) else {
            continue;
        };
        for def in extract_functions_via_ast(&content) {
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

    // 用 AST 提取的 call_expressions
    for caller in &all_defs {
        for callee in &caller.calls {
            if is_keyword(callee) {
                continue;
            }
            if !known.contains(callee.as_str()) {
                continue;
            }
            if callee == &caller.name {
                continue; // 跳过自递归边以减少噪声
            }
            edges.push(CallEdge {
                caller: caller.name.clone(),
                callee: callee.clone(),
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

struct FnDef {
    name: String,
    calls: Vec<String>,
}

/// 用 tree-sitter AST 提取函数定义及其调用
fn extract_functions_via_ast(content: &str) -> Vec<FnDef> {
    let mut defs = Vec::new();

    let mut parser = tree_sitter::Parser::new();
    let lang: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
    if parser.set_language(&lang).is_err() {
        return defs;
    }

    let tree = match parser.parse(content, None) {
        Some(t) => t,
        None => return defs,
    };

    let root = tree.root_node();
    let mut cursor = root.walk();

    // 递归遍历找 function_item
    collect_fn_defs(&mut cursor, content, &mut defs);

    defs
}

/// 递归遍历 AST，收集函数定义及其调用
fn collect_fn_defs(
    cursor: &mut tree_sitter::TreeCursor,
    source: &str,
    defs: &mut Vec<FnDef>,
) {
    let node = cursor.node();

    if node.kind() == "function_item" || node.kind() == "function_signature_item" {
        // 提取函数名
        let name = node
            .child_by_field_name("name")
            .and_then(|n| n.utf8_text(source.as_bytes()).ok())
            .map(|s| s.to_string())
            .unwrap_or_default();

        if !name.is_empty() {
            // 在函数 body 中查找 call_expression
            let mut calls = Vec::new();
            let body = node.child_by_field_name("body");
            if let Some(body) = body {
                let mut body_cursor = body.walk();
                collect_calls(&mut body_cursor, source, &mut calls);
            }
            defs.push(FnDef { name, calls });
        }
    }

    // 递归子节点
    if cursor.goto_first_child() {
        loop {
            collect_fn_defs(cursor, source, defs);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        cursor.goto_parent();
    }
}

/// 递归遍历 AST 节点，收集 call_expression 中的函数名
fn collect_calls(
    cursor: &mut tree_sitter::TreeCursor,
    source: &str,
    calls: &mut Vec<String>,
) {
    let node = cursor.node();

    if node.kind() == "call_expression" {
        // call_expression 的第一个子节点是 function（通常是 identifier 或 field_expression）
        if let Some(func) = node.child_by_field_name("function") {
            if let Some(name) = extract_call_name(&func, source) {
                calls.push(name);
            }
        }
    }

    // 也收集 macro_invocation
    if node.kind() == "macro_invocation" {
        if let Some(macro_id) = node.child_by_field_name("macro") {
            if let Ok(text) = macro_id.utf8_text(source.as_bytes()) {
                calls.push(text.to_string());
            }
        }
    }

    // 递归子节点
    if cursor.goto_first_child() {
        loop {
            collect_calls(cursor, source, calls);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        cursor.goto_parent();
    }
}

/// 从 call_expression 的 function 节点提取被调用函数名
/// 支持：identifier（foo()）、field_expression（obj.method()）
fn extract_call_name(node: &tree_sitter::Node, source: &str) -> Option<String> {
    match node.kind() {
        "identifier" => node.utf8_text(source.as_bytes()).ok().map(|s| s.to_string()),
        "field_expression" => {
            // obj.method() → 提取 method 名
            node.child_by_field_name("field")
                .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                .map(|s| s.to_string())
        }
 "scoped_identifier" => {
            // Module::function() → 提取最后一段
            node.utf8_text(source.as_bytes())
                .ok()
                .map(|s| s.rsplit("::").next().unwrap_or(s).to_string())
        }
        _ => None,
    }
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