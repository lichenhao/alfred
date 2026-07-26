//! 简化 AST — 按行分割，每个逻辑块作为一个节点

use std::path::Path;

use alfred_core::{AstNode, AstTree};
use alfred_proto::PerceptionError;

/// 构建简化 AST 树：根节点为 "file"，按行生成叶子节点
pub(crate) fn build_ast(path: &Path) -> Result<AstTree, PerceptionError> {
    if !path.exists() {
        return Err(PerceptionError::NotFound(path.display().to_string()));
    }
    let content = std::fs::read_to_string(path)
        .map_err(|e| PerceptionError::ParseError(format!("read {}: {}", path.display(), e)))?;

    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len() as u32;

    let mut children = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let kind = if trimmed.is_empty() {
            "blank"
        } else if trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with("*")
        {
            "comment"
        } else if trimmed.starts_with("fn ") || trimmed.contains(" fn ") {
            "function"
        } else if trimmed.starts_with("struct ") {
            "struct"
        } else if trimmed.starts_with("enum ") {
            "enum"
        } else if trimmed.starts_with("trait ") {
            "trait"
        } else if trimmed.starts_with("impl ") {
            "impl"
        } else if trimmed.starts_with("use ") {
            "use"
        } else if trimmed.starts_with("mod ") {
            "module"
        } else {
            "line"
        };
        children.push(AstNode {
            kind: kind.to_string(),
            text: line.to_string(),
            children: Vec::new(),
            start_line: i as u32 + 1,
            end_line: i as u32 + 1,
        });
    }

    Ok(AstTree {
        root: AstNode {
            kind: "file".to_string(),
            text: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string(),
            children,
            start_line: 1,
            end_line: total.max(1),
        },
    })
}