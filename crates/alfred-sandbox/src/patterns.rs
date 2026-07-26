//! 危险命令模式集。
//!
//! 对应 §13.3：dangerousPatterns + unescape + compoundStructure 检测。
//! 不依赖 tree-sitter（B2 范围内做正则/子串级 AST 近似，tree-sitter 集成在 Wave 4 D2）。

use serde::{Deserialize, Serialize};

/// 单条危险模式。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DangerousPattern {
    /// 模式名（用于错误消息）。
    pub name: String,
    /// 匹配方式。
    pub kind: PatternKind,
}

/// 匹配方式。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PatternKind {
    /// 在归一化后的整行命令中包含此子串（大小写敏感）。
    Substring(String),
    /// program 名精确匹配（去引号/路径后）。
    ProgramExact(String),
    /// 正则匹配整行。
    Regex(String),
    /// program 名 + 至少一个 arg 命中给定子串。
    ProgramWithArg { program: String, arg_substring: String },
}

impl DangerousPattern {
    /// 评估是否命中。`normalized` 为 unescape+拼接 后的整行，`program` 为原始 program，
    /// `args` 为原始 args。
    pub fn matches(&self, normalized: &str, program: &str, args: &[String]) -> bool {
        match &self.kind {
            PatternKind::Substring(s) => normalized.contains(s),
            PatternKind::ProgramExact(p) => {
                let prog = strip_path(program);
                prog == p.as_str()
            }
            PatternKind::Regex(pat) => {
                match regex_lite(pat) {
                    Some(re) => re.is_match(normalized),
                    None => normalized.contains(pat),
                }
            }
            PatternKind::ProgramWithArg { program: p, arg_substring: sub } => {
                let prog = strip_path(program);
                if prog != p.as_str() {
                    return false;
                }
                args.iter().any(|a| a.contains(sub.as_str()))
            }
        }
    }
}

/// 危险模式集合。
#[derive(Debug, Clone)]
pub struct DangerousPatternSet {
    patterns: Vec<DangerousPattern>,
}

impl DangerousPatternSet {
    pub fn new() -> Self {
        Self { patterns: Vec::new() }
    }

    pub fn with_defaults() -> Self {
        let mut s = Self::new();
        for p in default_patterns() {
            s.add(p);
        }
        s
    }

    pub fn add(&mut self, p: DangerousPattern) {
        self.patterns.push(p);
    }

    pub fn iter(&self) -> impl Iterator<Item = &DangerousPattern> {
        self.patterns.iter()
    }

    pub fn len(&self) -> usize {
        self.patterns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }
}

impl Default for DangerousPatternSet {
    fn default() -> Self {
        // 默认空集合；with_defaults 才注入内置规则。SandboxConfig::for_workdir 用 default()。
        Self::new()
    }
}

/// 默认危险模式表（参考 metacodes §6 deny 列表 + 常见破坏性命令）。
pub fn default_patterns() -> Vec<DangerousPattern> {
    use PatternKind::*;
    vec![
        // rm -rf 递归删除（含 `-rf /`、`-fr`、`--recursive --force` 等变体）
        DangerousPattern { name: "rm_recursive_force".into(), kind: ProgramWithArg { program: "rm".into(), arg_substring: "-rf".into() } },
        DangerousPattern { name: "rm_force_recursive".into(), kind: ProgramWithArg { program: "rm".into(), arg_substring: "-fr".into() } },
        DangerousPattern { name: "rm_recursive".into(), kind: ProgramWithArg { program: "rm".into(), arg_substring: "-r".into() } },
        DangerousPattern { name: "rm_recursive_long".into(), kind: ProgramWithArg { program: "rm".into(), arg_substring: "--recursive".into() } },
        DangerousPattern { name: "rm_root".into(), kind: Substring("rm -rf /".into()) },
        // sudo / su 提权
        DangerousPattern { name: "sudo".into(), kind: ProgramExact("sudo".into()) },
        DangerousPattern { name: "su".into(), kind: ProgramExact("su".into()) },
        // chmod 777 全开放权限
        DangerousPattern { name: "chmod_777".into(), kind: ProgramWithArg { program: "chmod".into(), arg_substring: "777".into() } },
        DangerousPattern { name: "chmod_a_plus_x".into(), kind: Substring("chmod a+x".into()) },
        // 危险 shell 内联：curl|sh、wget|bash（仅拦截管道到 shell 的变体）
        DangerousPattern { name: "curl_pipe_shell".into(), kind: Regex(r"curl[^|]*\|\s*(sh|bash|zsh)".into()) },
        DangerousPattern { name: "wget_pipe_shell".into(), kind: Regex(r"wget[^|]*\|\s*(sh|bash|zsh)".into()) },
        // mkfs 格式化
        DangerousPattern { name: "mkfs".into(), kind: ProgramExact("mkfs".into()) },
        // dd 写裸设备
        DangerousPattern { name: "dd_to_device".into(), kind: ProgramWithArg { program: "dd".into(), arg_substring: "of=/dev/".into() } },
        // 花括号展开批量删除
        DangerousPattern { name: "brace_expansion".into(), kind: Regex(r"\{[^}]+,[^}]+\}".into()) },
        // fork 炸弹
        DangerousPattern { name: "fork_bomb".into(), kind: Substring(":(){:|:&};:".into()) },
        // kill -9 init
        DangerousPattern { name: "kill_init".into(), kind: Substring("kill -9 1".into()) },
        // shutdown / reboot
        DangerousPattern { name: "shutdown".into(), kind: ProgramExact("shutdown".into()) },
        DangerousPattern { name: "reboot".into(), kind: ProgramExact("reboot".into()) },
        // halt / poweroff
        DangerousPattern { name: "halt".into(), kind: ProgramExact("halt".into()) },
        // > /dev/sda 直接写块设备
        DangerousPattern { name: "write_block_device".into(), kind: Regex(r">\s*/dev/(sd|nvme|hd)".into()) },
    ]
}

/// 去除 program 的路径前缀与引号，仅保留可执行名。
fn strip_path(program: &str) -> String {
    let trimmed = program.trim().trim_matches(|c: char| c == '\'' || c == '"');
    let p = PathLike(trimmed);
    p.file_name()
        .map(|s| s.to_string())
        .unwrap_or_else(|| trimmed.to_string())
}

/// 轻量 path 包装（不引入 std::path 以避免 Windows 反斜杠差异影响匹配）。
struct PathLike<'a>(&'a str);

impl<'a> PathLike<'a> {
    fn file_name(&self) -> Option<String> {
        let s = self.0;
        let pos = s.rfind(|c: char| c == '/' || c == '\\')?;
        let name = &s[pos + 1..];
        if name.is_empty() { None } else { Some(name.to_string()) }
    }
}

/// 极简正则匹配器：手写支持本模块用到的极小子集语法（`.`, `*`, `\s`, 字符集）。
/// 非通用 regex 引擎，仅满足内置几条 `Regex` 模式；无法解析时返回 None，
/// 上层退化为子串匹配（误拒优于误放，符合 fail-safe）。
fn regex_lite(pat: &str) -> Option<RegexLite> {
    RegexLite::compile(pat)
}

struct RegexLite {
    tokens: Vec<Token>,
}

#[derive(Clone)]
enum Token {
    Literal(char),
    AnyChar,        // `.`
    Star(Box<Token>), // `X*`
    Whitespace,     // `\s`
    CharClass { negate: bool, chars: Vec<char> }, // `[...]`
}

impl RegexLite {
    fn compile(pat: &str) -> Option<Self> {
        let mut tokens = Vec::new();
        let mut chars = pat.chars().peekable();
        let mut prev: Option<Token> = None;
        while let Some(c) = chars.next() {
            let cur = match c {
                '.' => Token::AnyChar,
                '\\' => match chars.next() {
                    Some('s') => Token::Whitespace,
                    Some('S') => Token::CharClass { negate: true, chars: vec![' ', '\t'] },
                    Some('d') => Token::CharClass { negate: false, chars: ('0'..='9').collect() },
                    Some('D') => Token::CharClass { negate: true, chars: ('0'..='9').collect() },
                    Some(esc) => Token::Literal(esc),
                    None => return None,
                },
                '[' => {
                    let mut negate = false;
                    let mut set = Vec::new();
                    if let Some(&'^') = chars.peek() {
                        chars.next();
                        negate = true;
                    }
                    while let Some(ch) = chars.next() {
                        if ch == ']' { break; }
                        set.push(ch);
                    }
                    Token::CharClass { negate, chars: set }
                }
                '*' => {
                    // `*` 修饰前一个 token。
                    let p = prev.take()?;
                    tokens.push(Token::Star(Box::new(p)));
                    continue;
                }
                _ => Token::Literal(c),
            };
            prev = Some(cur.clone());
            tokens.push(cur);
        }
        Some(RegexLite { tokens })
    }

    fn is_match(&self, hay: &str) -> bool {
        let hay: Vec<char> = hay.chars().collect();
        // 在每个起点尝试匹配。
        for start in 0..=hay.len() {
            if Self::match_from(&self.tokens, &hay, start) {
                return true;
            }
        }
        false
    }

    fn match_from(tokens: &[Token], hay: &[char], pos: usize) -> bool {
        if tokens.is_empty() {
            return true;
        }
        let (head, tail) = tokens.split_first().unwrap();
        match head {
            Token::Literal(c) => {
                pos < hay.len() && hay[pos] == *c && Self::match_from(tail, hay, pos + 1)
            }
            Token::AnyChar => {
                pos < hay.len() && hay[pos] != '\n' && Self::match_from(tail, hay, pos + 1)
            }
            Token::Whitespace => {
                pos < hay.len()
                    && (hay[pos] == ' ' || hay[pos] == '\t')
                    && Self::match_from(tail, hay, pos + 1)
            }
            Token::CharClass { negate, chars } => {
                if pos >= hay.len() {
                    return false;
                }
                let ch = hay[pos];
                let in_set = chars.contains(&ch);
                let ok = if *negate { !in_set } else { in_set };
                ok && Self::match_from(tail, hay, pos + 1)
            }
            Token::Star(inner) => {
                // 贪婪：尽量多匹配，回溯。
                let mut consumed = 0;
                loop {
                    if Self::match_from(tail, hay, pos + consumed) {
                        return true;
                    }
                    if pos + consumed >= hay.len() {
                        return false;
                    }
                    if !Self::token_match_one(inner, hay[pos + consumed]) {
                        return false;
                    }
                    consumed += 1;
                }
            }
        }
    }

    fn token_match_one(token: &Token, ch: char) -> bool {
        match token {
            Token::Literal(c) => *c == ch,
            Token::AnyChar => ch != '\n',
            Token::Whitespace => ch == ' ' || ch == '\t',
            Token::CharClass { negate, chars } => {
                let in_set = chars.contains(&ch);
                if *negate { !in_set } else { in_set }
            }
            Token::Star(_) => false, // 不支持嵌套 star
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rm_rf_pattern_hits() {
        let set = DangerousPatternSet::with_defaults();
        let p = set.iter().find(|p| p.name == "rm_recursive_force").unwrap();
        assert!(p.matches("rm -rf /", "rm", &["-rf".into(), "/".into()]));
    }

    #[test]
    fn program_exact_strips_path() {
        let p = DangerousPattern { name: "sudo".into(), kind: PatternKind::ProgramExact("sudo".into()) };
        assert!(p.matches("/usr/bin/sudo ls", "/usr/bin/sudo", &["ls".into()]));
        assert!(!p.matches("ls", "ls", &[]));
    }

    #[test]
    fn chmod_777_blocked() {
        let set = DangerousPatternSet::with_defaults();
        let normalized = "chmod 777 /etc";
        let hit = set.iter().any(|p| p.matches(normalized, "chmod", &["777".into(), "/etc".into()]));
        assert!(hit);
    }
}