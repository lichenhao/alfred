//! 极简 glob 模式匹配
//!
//! 支持：
//! - `*`：匹配单层任意字符（不跨路径分隔符）
//! - `**`：匹配任意层级（含零层）路径
//! - `?`：匹配单个非分隔符字符
//! - 字面字符按原样匹配（大小写敏感按平台：Windows/macOS 不敏感，Linux 敏感）
//!
//! 仅用于 `Read`/`Write` 路径匹配，不引入外部 glob crate 依赖。

use std::path::MAIN_SEPARATOR;

/// 将路径归一化为正斜杠形式，便于跨平台匹配。
pub fn normalize(path: &str) -> String {
    path.replace('\\', "/").replace(MAIN_SEPARATOR, "/")
}

/// 判断当前平台是否大小写敏感。
pub fn is_case_sensitive() -> bool {
    cfg!(not(any(target_os = "windows", target_os = "macos")))
}

/// glob 匹配入口。
///
/// `pattern` 与 `target` 均为归一化（正斜杠）后的路径。
/// 大小写敏感性由平台决定，可通过 `case_sensitive` 显式覆盖。
pub fn matches(pattern: &str, target: &str) -> bool {
    let cs = is_case_sensitive();
    matches_with(pattern, target, cs)
}

pub fn matches_with(pattern: &str, target: &str, case_sensitive: bool) -> bool {
    let pat = if case_sensitive {
        pattern.to_string()
    } else {
        pattern.to_lowercase()
    };
    let tgt = if case_sensitive {
        target.to_string()
    } else {
        target.to_lowercase()
    };
    // 将模式拆分为 token 序列：`**`、`*`、`?` 或字面字符段。
    let tokens = tokenize(&pat);
    let target_chars: Vec<char> = tgt.chars().collect();
    match_tokens(&tokens, 0, &target_chars, 0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    DoubleStar, // **
    Star,       // *
    Question,   // ?
    Literal(String),
}

fn tokenize(pattern: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '*' {
            if !buf.is_empty() {
                tokens.push(Token::Literal(std::mem::take(&mut buf)));
            }
            if i + 1 < chars.len() && chars[i + 1] == '*' {
                tokens.push(Token::DoubleStar);
                i += 2;
                // 消化紧跟的 `/`（`**/` 视为可跨层）
                if i < chars.len() && chars[i] == '/' {
                    i += 1;
                }
            } else {
                tokens.push(Token::Star);
                i += 1;
            }
        } else if c == '?' {
            if !buf.is_empty() {
                tokens.push(Token::Literal(std::mem::take(&mut buf)));
            }
            tokens.push(Token::Question);
            i += 1;
        } else {
            buf.push(c);
            i += 1;
        }
    }
    if !buf.is_empty() {
        tokens.push(Token::Literal(buf));
    }
    tokens
}

fn match_tokens(tokens: &[Token], ti: usize, target: &[char], si: usize) -> bool {
    if ti == tokens.len() {
        return si == target.len();
    }
    match &tokens[ti] {
        Token::DoubleStar => {
            // `**` 匹配任意（含零）字符序列，包括分隔符。
            // 尝试从当前位置开始的所有剩余长度。
            for k in si..=target.len() {
                if match_tokens(tokens, ti + 1, target, k) {
                    return true;
                }
            }
            false
        }
        Token::Star => {
            // `*` 匹配任意非分隔符序列。
            let mut k = si;
            // 先尝试匹配零字符
            if match_tokens(tokens, ti + 1, target, si) {
                return true;
            }
            while k < target.len() && target[k] != '/' {
                k += 1;
                if match_tokens(tokens, ti + 1, target, k) {
                    return true;
                }
            }
            false
        }
        Token::Question => {
            if si < target.len() && target[si] != '/' {
                match_tokens(tokens, ti + 1, target, si + 1)
            } else {
                false
            }
        }
        Token::Literal(lit) => {
            let lit_chars: Vec<char> = lit.chars().collect();
            if si + lit_chars.len() > target.len() {
                return false;
            }
            for (offset, lc) in lit_chars.iter().enumerate() {
                if target[si + offset] != *lc {
                    return false;
                }
            }
            match_tokens(tokens, ti + 1, target, si + lit_chars.len())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_match() {
        assert!(matches("src/main.rs", "src/main.rs"));
        assert!(!matches("src/main.rs", "src/lib.rs"));
    }

    #[test]
    fn star_single_segment() {
        assert!(matches("src/*.rs", "src/main.rs"));
        assert!(!matches("src/*.rs", "src/sub/main.rs"));
    }

    #[test]
    fn double_star_recursive() {
        assert!(matches("src/**/*.rs", "src/a/b/c/main.rs"));
        assert!(matches("src/**/*.rs", "src/main.rs"));
        assert!(matches("**/*.rs", "any/deep/path.rs"));
    }

    #[test]
    fn question_mark() {
        assert!(matches("src/?.rs", "src/a.rs"));
        assert!(!matches("src/?.rs", "src/ab.rs"));
        assert!(!matches("src/?.rs", "src//.rs"));
    }

    #[test]
    fn normalize_paths() {
        assert_eq!(normalize("src\\sub\\main.rs"), "src/sub/main.rs");
    }

    #[test]
    fn prefix_glob() {
        assert!(matches("docs/**", "docs/arch.md"));
        assert!(matches("docs/**", "docs/sub/x.md"));
        assert!(!matches("docs/**", "src/x.rs"));
    }
}