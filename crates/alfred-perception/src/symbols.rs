//! 符号提取 — 使用正则扫描 Rust 源文件
//!
//! 当前仅支持 Rust 语法（Wave 2 范围）。Wave 3 引入 tree-sitter 后
//! 将被替换为多语言 AST 实现。

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use alfred_core::{Location, Symbol, SymbolKind};
use alfred_proto::PerceptionError;

struct PatternEntry {
    kind: SymbolKind,
    re: Regex,
}

static SYMBOL_PATTERNS: OnceLock<Vec<PatternEntry>> = OnceLock::new();

fn patterns() -> &'static [PatternEntry] {
    SYMBOL_PATTERNS.get_or_init(|| {
        vec![
            entry(
                SymbolKind::Function,
                r"\b(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
            ),
            entry(
                SymbolKind::Struct,
                r"\b(?:pub(?:\([^)]*\))?\s+)?struct\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
            ),
            entry(
                SymbolKind::Enum,
                r"\b(?:pub(?:\([^)]*\))?\s+)?enum\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
            ),
            entry(
                SymbolKind::Trait,
                r"\b(?:pub(?:\([^)]*\))?\s+)?trait\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
            ),
            entry(
                SymbolKind::Module,
                r"\b(?:pub(?:\([^)]*\))?\s+)?mod\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
            ),
            entry(
                SymbolKind::Constant,
                r"\b(?:pub(?:\([^)]*\))?\s+)?const\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
            ),
            entry(
                SymbolKind::TypeAlias,
                r"\b(?:pub(?:\([^)]*\))?\s+)?type\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
            ),
            entry(
                SymbolKind::Macro,
                r"\bmacro_rules!\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)",
            ),
        ]
    })
}

fn entry(kind: SymbolKind, pattern: &str) -> PatternEntry {
    PatternEntry {
        kind,
        re: Regex::new(pattern).expect("invalid symbol pattern"),
    }
}

/// 从文件内容提取符号
pub(crate) fn extract_from_content(path: &Path, content: &str) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    let patterns = patterns();
    for (i, line) in content.lines().enumerate() {
        let lineno = i as u32 + 1;
        let trimmed = line.trim_start();
        // 跳过注释行
        if trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with("*") {
            continue;
        }
        for pe in patterns {
            if let Some(caps) = pe.re.captures(line) {
                let name = caps
                    .name("name")
                    .map(|m| m.as_str().trim().to_string())
                    .unwrap_or_default();
                if name.is_empty() {
                    continue;
                }
                let col = caps
                    .name("name")
                    .map(|m| m.start() as u32 + 1)
                    .unwrap_or(1);
                symbols.push(Symbol {
                    name,
                    kind: pe.kind,
                    location: Location {
                        path: path.to_path_buf(),
                        line: lineno,
                        column: col,
                        end_line: None,
                    },
                });
                break; // 一行只匹配一种符号
            }
        }
    }
    symbols
}

/// 从文件路径提取符号
pub(crate) fn extract_symbols(path: &Path) -> Result<Vec<Symbol>, PerceptionError> {
    if !path.exists() {
        return Err(PerceptionError::NotFound(path.display().to_string()));
    }
    let content = std::fs::read_to_string(path)
        .map_err(|e| PerceptionError::ParseError(format!("read {}: {}", path.display(), e)))?;
    Ok(extract_from_content(path, &content))
}

/// 判断一行是否为符号定义（用于 references 过滤）
pub(crate) fn looks_like_definition(line: &str, symbol: &str) -> bool {
    let patterns = patterns();
    for pe in patterns {
        if let Some(caps) = pe.re.captures(line) {
            if let Some(name) = caps.name("name") {
                if name.as_str().trim() == symbol {
                    return true;
                }
            }
        }
    }
    false
}