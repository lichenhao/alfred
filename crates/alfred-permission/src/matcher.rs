//! 规则匹配逻辑
//!
//! 按 `PermissionScope` 分派：
//! - `Read` / `Write`：glob 匹配路径
//! - `Exec`：命令前缀匹配（`npm run:*` → 以 `npm run` 开头）
//! - `Net`：域名匹配（精确或 `*.example.com` 后缀通配）
//! - `Mcp`：工具名匹配（精确或前缀 `mcp__server__*`）

use alfred_proto::{PermissionRule, PermissionScope};

use crate::glob;

/// 判断规则是否匹配请求目标。
pub fn rule_matches(rule: &PermissionRule, target: &str) -> bool {
    match rule.scope {
        PermissionScope::Read | PermissionScope::Write => path_matches(&rule.pattern, target),
        PermissionScope::Exec => exec_prefix_matches(&rule.pattern, target),
        PermissionScope::Net => domain_matches(&rule.pattern, target),
        PermissionScope::Mcp => mcp_name_matches(&rule.pattern, target),
    }
}

fn path_matches(pattern: &str, target: &str) -> bool {
    let pat = glob::normalize(pattern);
    let tgt = glob::normalize(target);
    glob::matches(&pat, &tgt)
}

/// 命令前缀匹配：支持 `npm run:*` 风格。
///
/// - `prog` / `prog:*` → 以 `prog` 开头
/// - `prog subcmd:*` → 以 `prog subcmd` 开头
fn exec_prefix_matches(pattern: &str, target: &str) -> bool {
    let pat = pattern.trim();
    let tgt = target.trim();
    // 形如 `npm run:*`：去掉 `:*` 后做前缀匹配，且要求 target 以 pattern 前缀开头
    let pat_core = pat
        .strip_suffix(":*")
        .or_else(|| pat.strip_suffix("*"))
        .unwrap_or(pat);
    let pat_core = pat_core.trim_end();
    if pat_core.is_empty() {
        return true; // 全通配
    }
    // 大小写不敏感（命令名跨平台习惯）
    let p = pat_core.to_lowercase();
    let t = tgt.to_lowercase();
    // 前缀匹配且边界合理：target == pat_core 或 target 在 pat_core 后是空白/分隔符
    if t == p {
        return true;
    }
    if let Some(rest) = t.strip_prefix(&p) {
        // 边界：剩余以空格开头或 pat_core 末尾已含空格
        return rest.is_empty()
            || rest.starts_with(' ')
            || p.ends_with(' ')
            || p.ends_with('/');
    }
    false
}

/// 域名匹配：精确或 `*.example.com` 后缀通配。
fn domain_matches(pattern: &str, target: &str) -> bool {
    let pat = pattern.trim().to_lowercase();
    let tgt = target.trim().to_lowercase();
    if let Some(suffix) = pat.strip_prefix("*.") {
        // `*.example.com` 匹配 `foo.example.com`、`a.b.example.com`，不匹配 `example.com`
        return tgt.ends_with(&format!(".{suffix}")) || tgt == suffix;
    }
    if pat == "*" || pat.is_empty() {
        return true;
    }
    // 去除 scheme
    let tgt_host = tgt
        .split("://")
        .nth(1)
        .unwrap_or(&tgt)
        .split('/')
        .next()
        .unwrap_or(&tgt);
    tgt_host == pat
}

/// MCP 工具名匹配：精确或前缀 `mcp__server__*`。
fn mcp_name_matches(pattern: &str, target: &str) -> bool {
    let pat = pattern.trim();
    let tgt = target.trim();
    if pat == "*" || pat.is_empty() {
        return true;
    }
    if let Some(prefix) = pat.strip_suffix("*") {
        return tgt.starts_with(prefix);
    }
    pat == tgt
}

#[cfg(test)]
mod tests {
    use super::*;
    use alfred_proto::{PermissionDecision, PermissionRule, PermissionScope};

    fn rule(scope: PermissionScope, pattern: &str) -> PermissionRule {
        PermissionRule {
            scope,
            pattern: pattern.to_string(),
            decision: PermissionDecision::Allow,
            source: "test".to_string(),
        }
    }

    #[test]
    fn read_glob_match() {
        let r = rule(PermissionScope::Read, "src/**/*.rs");
        assert!(rule_matches(&r, "src/a/b/main.rs"));
        assert!(!rule_matches(&r, "docs/x.md"));
    }

    #[test]
    fn exec_prefix_match() {
        let r = rule(PermissionScope::Exec, "npm run:*");
        assert!(rule_matches(&r, "npm run build"));
        assert!(rule_matches(&r, "npm run test"));
        assert!(!rule_matches(&r, "npm install"));
    }

    #[test]
    fn exec_exact_match() {
        let r = rule(PermissionScope::Exec, "git status");
        assert!(rule_matches(&r, "git status"));
        assert!(!rule_matches(&r, "git push"));
    }

    #[test]
    fn net_wildcard_match() {
        let r = rule(PermissionScope::Net, "*.github.com");
        assert!(rule_matches(&r, "api.github.com"));
        assert!(rule_matches(&r, "raw.github.com"));
        assert!(!rule_matches(&r, "example.com"));
    }

    #[test]
    fn net_exact_match() {
        let r = rule(PermissionScope::Net, "crates.io");
        assert!(rule_matches(&r, "crates.io"));
        assert!(rule_matches(&r, "https://crates.io/api/v1"));
    }

    #[test]
    fn mcp_prefix_match() {
        let r = rule(PermissionScope::Mcp, "mcp__github__*");
        assert!(rule_matches(&r, "mcp__github__create_issue"));
        assert!(!rule_matches(&r, "mcp__gitlab__push"));
    }
}