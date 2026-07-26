//! Protected paths — 关键路径默认 `Deny`（最高优先级硬门）
//!
//! 覆盖：
//! - Unix：`~/.ssh`、`/etc`、`/root`、`/var/log`、`/proc`、`/sys`
//! - Windows：`%SystemRoot%\System32`、`%USERPROFILE%\.ssh`、注册表相关路径
//!
//! 匹配方式：归一化后做前缀匹配（路径分隔符敏感，避免 `etc` 误命中 `etcetera`）。
//! 平台无关默认集 + 平台特定补充。

use std::path::PathBuf;

use alfred_proto::{PermissionDecision, PermissionScope};

/// 受保护路径集合
#[derive(Debug, Clone)]
pub struct ProtectedPaths {
    /// 归一化（正斜杠、小写）后的前缀列表
    prefixes: Vec<String>,
}

impl ProtectedPaths {
    /// 构建默认受保护路径集（含跨平台 + 当前平台特定项）
    pub fn default_for_platform() -> Self {
        let mut prefixes: Vec<String> = Vec::new();

        // 跨平台通用：.ssh / .aws / .gnupg
        if let Some(home) = home_dir() {
            let h = normalize(&home.to_string_lossy());
            push(&mut prefixes, &format!("{h}/.ssh"));
            push(&mut prefixes, &format!("{h}/.aws"));
            push(&mut prefixes, &format!("{h}/.gnupg"));
            push(&mut prefixes, &format!("{h}/.config/alfred/credentials"));
        }

        if cfg!(windows) {
            // Windows 系统目录
            if let Ok(sysroot) = std::env::var("SystemRoot") {
                let sr = normalize(&sysroot);
                push(&mut prefixes, &format!("{sr}/system32"));
                push(&mut prefixes, &format!("{sr}/system"));
            }
            // Windows 用户凭证目录
            if let Some(home) = home_dir() {
                let h = normalize(&home.to_string_lossy());
                push(&mut prefixes, &format!("{h}/AppData/Roaming/Microsoft/Credentials"));
                push(&mut prefixes, &format!("{h}/AppData/Local/Microsoft/Credentials"));
            }
        } else {
            // Unix 系统路径
            push(&mut prefixes, "/etc");
            push(&mut prefixes, "/root");
            push(&mut prefixes, "/var/log");
            push(&mut prefixes, "/proc");
            push(&mut prefixes, "/sys");
            push(&mut prefixes, "/dev");
        }

        Self { prefixes }
    }

    /// 自定义前缀集合（归一化后小写）
    pub fn new(prefixes: Vec<String>) -> Self {
        let prefixes = prefixes
            .into_iter()
            .map(|p| normalize(&p).to_lowercase())
            .collect();
        Self { prefixes }
    }

    /// 追加一条受保护前缀
    pub fn add(&mut self, prefix: &str) {
        let n = normalize(prefix).to_lowercase();
        if !self.prefixes.contains(&n) {
            self.prefixes.push(n);
        }
    }

    /// 判断给定路径是否受保护。
    ///
    /// 仅对 `Read` / `Write` scope 有意义；其它 scope 返回 false。
    pub fn is_protected(&self, scope: PermissionScope, target: &str) -> bool {
        match scope {
            PermissionScope::Read | PermissionScope::Write => {}
            _ => return false,
        }
        let t = normalize(target).to_lowercase();
        // 去除尾部分隔符，避免 `/etc/` vs `/etc` 差异
        let t = t.trim_end_matches('/').to_string();
        for p in &self.prefixes {
            let p = p.trim_end_matches('/');
            if t == *p || t.starts_with(&format!("{p}/")) {
                return true;
            }
        }
        false
    }

    /// 命中受保护路径时的默认决策
    pub fn protected_decision() -> PermissionDecision {
        PermissionDecision::Deny {
            reason: "protected path: access denied by fail-safe policy".to_string(),
        }
    }
}

impl Default for ProtectedPaths {
    fn default() -> Self {
        Self::default_for_platform()
    }
}

fn push(out: &mut Vec<String>, s: &str) {
    let n = normalize(s).to_lowercase();
    if !out.contains(&n) {
        out.push(n);
    }
}

fn normalize(p: &str) -> String {
    p.replace('\\', "/")
}

fn home_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    } else {
        std::env::var_os("HOME").map(PathBuf::from)
    }
    .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_protected_ssh() {
        let p = ProtectedPaths::new(vec!["/home/user/.ssh".to_string()]);
        assert!(p.is_protected(
            PermissionScope::Write,
            "/home/user/.ssh/id_rsa"
        ));
        assert!(p.is_protected(
            PermissionScope::Read,
            "/home/user/.ssh/config"
        ));
        assert!(!p.is_protected(
            PermissionScope::Read,
            "/home/user/projects/main.rs"
        ));
    }

    #[test]
    fn detects_protected_etc() {
        let p = ProtectedPaths::new(vec!["/etc".to_string()]);
        assert!(p.is_protected(PermissionScope::Read, "/etc/passwd"));
        assert!(p.is_protected(PermissionScope::Write, "/etc/hosts"));
        // 边界：`/etcetera` 不应误命中
        assert!(!p.is_protected(PermissionScope::Read, "/etcetera/config"));
    }

    #[test]
    fn ignores_non_path_scopes() {
        let p = ProtectedPaths::new(vec!["/etc".to_string()]);
        assert!(!p.is_protected(PermissionScope::Exec, "/etc/passwd"));
        assert!(!p.is_protected(PermissionScope::Net, "/etc/passwd"));
    }

    #[test]
    fn windows_separator_normalized() {
        let p = ProtectedPaths::new(vec!["C:\\Users\\me\\.ssh".to_string()]);
        assert!(p.is_protected(
            PermissionScope::Read,
            "C:/Users/me/.ssh/id_rsa"
        ));
        assert!(p.is_protected(
            PermissionScope::Write,
            "C:\\Users\\me\\.ssh\\id_rsa"
        ));
    }
}