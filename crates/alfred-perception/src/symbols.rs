//! 符号提取 — 基于 tree-sitter Query 的多语言符号扫描
//!
//! 用 tree-sitter 遍历 AST，提取函数/结构体/枚举/trait/模块/常量/类型别名/宏。
//! 当前支持 Rust。多语言扩展见 issues/P-01。

use std::path::Path;

use alfred_core::{Location, Symbol, SymbolKind};
use alfred_proto::PerceptionError;

use crate::ast::build_ast;

/// 从文件路径提取符号（通过 tree-sitter AST 遍历）
pub(crate) fn extract_symbols(path: &Path) -> Result<Vec<Symbol>, PerceptionError> {
    if !path.exists() {
        return Err(PerceptionError::NotFound(path.display().to_string()));
    }
    let content = std::fs::read_to_string(path)
        .map_err(|e| PerceptionError::ParseError(format!("read {}: {}", path.display(), e)))?;
    Ok(extract_from_content(path, &content))
}

/// 从文件内容提取符号（通过 tree-sitter AST 遍历）
pub(crate) fn extract_from_content(path: &Path, content: &str) -> Vec<Symbol> {
    let mut symbols = Vec::new();

    let mut parser = tree_sitter::Parser::new();
    let lang: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
    if parser.set_language(&lang).is_err() {
        return symbols;
    }

    let tree = match parser.parse(content, None) {
        Some(t) => t,
        None => return symbols,
    };

    let root = tree.root_node();
    let mut cursor = root.walk();

    // 递归遍历 AST，收集符号定义
    collect_symbols(&mut cursor, path, content, &mut symbols);

    symbols
}

/// 递归遍历 AST 节点，收集符号
fn collect_symbols(
    cursor: &mut tree_sitter::TreeCursor,
    path: &Path,
    source: &str,
    symbols: &mut Vec<Symbol>,
) {
    let node = cursor.node();

    if let Some(sym) = node_to_symbol(&node, path, source) {
        symbols.push(sym);
    }

    // 递归子节点
    if cursor.goto_first_child() {
        loop {
            collect_symbols(cursor, path, source, symbols);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        cursor.goto_parent();
    }
}

/// 将 tree-sitter 节点转换为 Symbol（如果是符号定义的话）
fn node_to_symbol(
    node: &tree_sitter::Node,
    path: &Path,
    source: &str,
) -> Option<Symbol> {
    let kind = match node.kind() {
        "function_item" | "function_signature_item" => SymbolKind::Function,
        "struct_item" => SymbolKind::Struct,
        "enum_item" => SymbolKind::Enum,
        "trait_item" => SymbolKind::Trait,
        "mod_item" => SymbolKind::Module,
        "const_item" => SymbolKind::Constant,
        "type_item" => SymbolKind::TypeAlias,
        "macro_definition" => SymbolKind::Macro,
        _ => return None,
    };

    // 提取名称：找到 name 子节点
    let name = node
        .child_by_field_name("name")
        .and_then(|n| n.utf8_text(source.as_bytes()).ok())
        .map(|s| s.to_string())
        .unwrap_or_default();

    if name.is_empty() {
        return None;
    }

    let col = (node.start_position().column + 1) as u32;
    let line = (node.start_position().row + 1) as u32;

    Some(Symbol {
        name,
        kind,
        location: Location {
            path: path.to_path_buf(),
            line,
            column: col,
            end_line: Some((node.end_position().row + 1) as u32),
        },
    })
}

/// 判断一行是否为符号定义（用于 references 过滤）
pub(crate) fn looks_like_definition(line: &str, symbol: &str) -> bool {
    // 简化检查：行包含符号名且包含定义关键字
    let keywords = ["fn ", "struct ", "enum ", "trait ", "mod ", "const ", "type ", "macro_rules!"];
    line.contains(symbol) && keywords.iter().any(|k| line.contains(k))
}