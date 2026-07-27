//! AST 构建器 — 基于 tree-sitter 的真实语法树
//!
//! 用 tree-sitter 解析源文件，递归生成 AstNode 树。
//! 当前支持 Rust（通过内置 grammar）。多语言扩展见 issues/P-01。

use std::path::Path;

use tree_sitter::{Parser, Node as TsNode};

use alfred_core::{AstNode, AstTree};
use alfred_proto::PerceptionError;

/// 用 tree-sitter 构建 AST 树
pub(crate) fn build_ast(path: &Path) -> Result<AstTree, PerceptionError> {
    if !path.exists() {
        return Err(PerceptionError::NotFound(path.display().to_string()));
    }
    let content = std::fs::read_to_string(path)
        .map_err(|e| PerceptionError::ParseError(format!("read {}: {}", path.display(), e)))?;

    let mut parser = Parser::new();
    // Rust grammar（tree-sitter-rust 0.23）
    let lang: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
    parser
        .set_language(&lang)
        .map_err(|e| PerceptionError::ParseError(format!("tree-sitter rust language: {}", e)))?;

    let tree = parser
        .parse(&content, None)
        .ok_or_else(|| PerceptionError::ParseError("tree-sitter parse returned None".to_string()))?;

    let root = tree.root_node();

    Ok(AstTree {
        root: convert_node(&root, &content, path),
    })
}

/// 递归转换 tree-sitter Node → AstNode
fn convert_node(node: &TsNode, source: &str, path: &Path) -> AstNode {
    let raw_kind = node.kind().to_string();
    let kind = map_kind(&raw_kind);
    let text = node
        .utf8_text(source.as_bytes())
        .unwrap_or("")
        .to_string();
    let start_line = (node.start_position().row + 1) as u32;
    let end_line = (node.end_position().row + 1) as u32;

    let mut children = Vec::new();
    let mut cursor = node.walk();
    // 遍历命名子节点（跳过匿名/token 节点）
    for i in 0..cursor.node().named_child_count() {
        if let Some(child) = cursor.node().named_child(i) {
            let child_kind = child.kind();
            if is_trivia(child_kind) {
                continue;
            }
            children.push(convert_node(&child, source, path));
        }
    }

    AstNode {
        kind,
        text: if children.is_empty() {
            text
        } else {
            // 非叶子节点只保留前 80 字符作为摘要
            text.chars().take(80).collect()
        },
        children,
        start_line,
        end_line,
    }
}

/// 判断是否为 trivia（注释/空白节点）
fn is_trivia(kind: &str) -> bool {
    matches!(
        kind,
        "line_comment" | "block_comment" | "whitespace" | "newline"
    )
}

/// 将 tree-sitter 原始 kind 映射为友好名称
/// 保持与旧正则版兼容（file/function/struct/enum/trait/impl/module 等）
fn map_kind(raw: &str) -> String {
    match raw {
        "source_file" => "file".to_string(),
        "function_item" | "function_signature_item" => "function".to_string(),
        "struct_item" => "struct".to_string(),
        "enum_item" => "enum".to_string(),
        "trait_item" => "trait".to_string(),
        "impl_item" => "impl".to_string(),
        "mod_item" => "module".to_string(),
        "use_declaration" => "use".to_string(),
        "const_item" => "constant".to_string(),
        "type_item" => "type_alias".to_string(),
        "macro_definition" => "macro".to_string(),
        "call_expression" => "call".to_string(),
        "let_declaration" => "let".to_string(),
        "expression_statement" => "expr".to_string(),
        other => other.to_string(),
    }
}