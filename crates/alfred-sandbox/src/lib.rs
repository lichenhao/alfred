//! alfred-sandbox — 默认 SandboxEngine 实现
//!
//! 实现 `alfred_core::SandboxEngine` trait，提供：
//! - 路径验证：防 `..` 穿越，限制在工作目录内（realpath 归一化 + glob 白名单）
//! - 命令验证：dangerousPatterns 模式匹配（`rm -rf` / `sudo` / `chmod 777` 等），
//!   含 unescape 转义绕过防护（§13.3 B1 修复）
//! - 网络验证：allowedDomains / deniedDomains 域名匹配（白名单优先 fail-safe）
//! - platform_profile：Windows(AppContainer) / Linux(Bubblewrap) / MacOS(Seatbelt) / None
//!
//! 设计原则：fail-safe 默认拒。沙箱是 permission 的子检查（§13.6），任何不确定
//! 情况一律拒绝。

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use parking_lot::RwLock;
use tracing::{debug, warn};

use alfred_core::{AccessMode, CommandSpec, SandboxEngine, SandboxProfile};
use alfred_proto::SandboxError;

pub mod patterns;

pub use patterns::{DangerousPattern, DangerousPatternSet, default_patterns};

/// 默认沙箱引擎。
///
/// 线程安全：内部状态用 `parking_lot::RwLock` 保护，所有方法可并发调用。
/// 路径检查为纯函数式（基于 canonicalize 失败时 fail-safe 拒绝）。
pub struct DefaultSandboxEngine {
    config: RwLock<SandboxConfig>,
}

/// 沙箱配置（可在运行时热更新）。
#[derive(Debug, Clone)]
pub struct SandboxConfig {
    /// 工作目录根（沙箱边界）。路径必须 canonicalize 成功才能生效。
    pub workdir: PathBuf,
    /// 允许读取的 glob 模式（相对 workdir 或绝对路径）。空 = 仅 workdir 内。
    pub allowed_read_globs: Vec<String>,
    /// 允许写入的 glob 模式。空 = 仅 workdir 内。
    pub allowed_write_globs: Vec<String>,
    /// 永远拒绝的路径 glob（deny 优先覆盖，对应 §13.2 protected paths）。
    pub denied_paths: Vec<String>,
    /// 危险命令模式集。
    pub dangerous_patterns: DangerousPatternSet,
    /// 网络白名单域名（精确 + `*.suffix` 通配）。空 = 拒绝全部（fail-safe）。
    pub allowed_domains: Vec<String>,
    /// 网络黑名单域名（优先于白名单）。
    pub denied_domains: Vec<String>,
    /// 是否启用网络（false = 全部网络拒绝）。
    pub network_enabled: bool,
    /// 平台 profile 覆盖（None = 自动检测）。
    pub platform_profile_override: Option<SandboxProfile>,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            workdir: PathBuf::from("."),
            allowed_read_globs: vec![],
            allowed_write_globs: vec![],
            denied_paths: vec![],
            dangerous_patterns: DangerousPatternSet::new(),
            allowed_domains: vec![],
            denied_domains: vec![],
            network_enabled: false,
            platform_profile_override: None,
        }
    }
}

impl DefaultSandboxEngine {
    /// 构造新引擎，使用给定配置。
    pub fn new(config: SandboxConfig) -> Self {
        Self { config: RwLock::new(config) }
    }

    /// 构造一个最小默认实例：工作目录为当前目录，默认危险模式，网络禁用。
    pub fn with_workdir(workdir: impl Into<PathBuf>) -> Self {
        Self::new(SandboxConfig::for_workdir(workdir))
    }

    /// 读取当前配置快照（用于测试与诊断）。
    pub fn config_snapshot(&self) -> SandboxConfig {
        self.config.read().clone()
    }

    /// 热更新配置。
    pub fn update_config(&self, new: SandboxConfig) {
        *self.config.write() = new;
    }
}

impl SandboxConfig {
    /// 创建一个绑定到指定工作目录的最小配置：默认危险模式 + 网络禁用。
    pub fn for_workdir(workdir: impl Into<PathBuf>) -> Self {
        Self {
            workdir: workdir.into(),
            allowed_read_globs: Vec::new(),
            allowed_write_globs: Vec::new(),
            denied_paths: Vec::new(),
            dangerous_patterns: DangerousPatternSet::default(),
            allowed_domains: Vec::new(),
            denied_domains: Vec::new(),
            network_enabled: false,
            platform_profile_override: None,
        }
    }
}

#[async_trait]
impl SandboxEngine for DefaultSandboxEngine {
    async fn validate_path(&self, path: &Path, mode: AccessMode) -> Result<(), SandboxError> {
        let cfg = self.config.read().clone();
        validate_path_inner(&cfg, path, mode)
    }

    async fn validate_command(&self, cmd: &CommandSpec) -> Result<(), SandboxError> {
        let cfg = self.config.read().clone();
        validate_command_inner(&cfg, cmd)
    }

    async fn validate_network(&self, target: &str) -> Result<(), SandboxError> {
        let cfg = self.config.read().clone();
        validate_network_inner(&cfg, target)
    }

    fn platform_profile(&self) -> SandboxProfile {
        let cfg = self.config.read();
        cfg.platform_profile_override.unwrap_or_else(detect_platform_profile)
    }
}

// ═══════════════════════════════════════════════════════════════
// 路径验证
// ═══════════════════════════════════════════════════════════════

fn validate_path_inner(
    cfg: &SandboxConfig,
    path: &Path,
    mode: AccessMode,
) -> Result<(), SandboxError> {
    // 1. 先做字面 `..` 检查（canonicalize 前的快速失败，防 symlink 尚未解析的穿越）。
    if contains_parent_traversal(path) {
        return Err(SandboxError::PathViolation(format!(
            "path contains '..' traversal component: {}",
            path.display()
        )));
    }

    // 2. canonicalize 工作目录（沙箱根）。失败则 fail-safe 拒绝。
    let workdir = match cfg.workdir.canonicalize() {
        Ok(p) => p,
        Err(e) => {
            warn!(error = %e, workdir = %cfg.workdir.display(), "sandbox workdir canonicalize failed");
            return Err(SandboxError::PathViolation(format!(
                "sandbox workdir unavailable: {}",
                e
            )));
        }
    };

    // 3. canonicalize 目标路径。若不存在则对其 lexically-normalized 形式做边界检查。
    let resolved = match path.canonicalize() {
        Ok(p) => p,
        Err(_) => {
            // 文件可能尚未创建（写场景）。用 workdir.join + normalize 做词法归一化。
            let joined = if path.is_absolute() {
                path.to_path_buf()
            } else {
                workdir.join(path)
            };
            lexical_normalize(&joined)
        }
    };

    // 4. 必须在 workdir 内（startsWith）。
    if !is_within(&resolved, &workdir) {
        return Err(SandboxError::PathViolation(format!(
            "path escapes sandbox workdir: {} (resolved {}) not within {}",
            path.display(),
            resolved.display(),
            workdir.display()
        )));
    }

    // 5. denied_paths 优先覆盖（protected paths，永远拒）。
    let rel = resolved.strip_prefix(&workdir).unwrap_or(&resolved);
    for pat in &cfg.denied_paths {
        if glob_matches(pat, rel) || glob_matches(pat, &resolved) {
            return Err(SandboxError::PathViolation(format!(
                "path matches denied pattern '{}': {}",
                pat,
                resolved.display()
            )));
        }
    }

    // 6. 按 mode 检查白名单 glob（若配置了白名单则必须命中；空 = workdir 内全允许）。
    let globs = match mode {
        AccessMode::Read => &cfg.allowed_read_globs,
        AccessMode::Write => &cfg.allowed_write_globs,
        AccessMode::Execute => &cfg.allowed_read_globs,
    };
    if !globs.is_empty() {
        let matched = globs.iter().any(|pat| {
            glob_matches(pat, rel) || glob_matches(pat, &resolved)
        });
        if !matched {
            return Err(SandboxError::PathViolation(format!(
                "path not matched by {} allow-glob: {}",
                mode_label(mode),
                resolved.display()
            )));
        }
    }

    debug!(path = %resolved.display(), ?mode, "sandbox path ok");
    Ok(())
}

fn mode_label(m: AccessMode) -> &'static str {
    match m {
        AccessMode::Read => "read",
        AccessMode::Write => "write",
        AccessMode::Execute => "execute",
    }
}

/// 检测路径中是否存在 `..` 组件（字面穿越）。`..` 必须是独立组件才算穿越。
/// 不把 `foo..bar` 这类文件名误判为穿越。
fn contains_parent_traversal(path: &Path) -> bool {
    path.components().any(|c| matches!(c, std::path::Component::ParentDir))
}

/// 词法归一化：解析 `.` / `..` 但不触及文件系统。
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                // 只有当上一级是正常组件时才弹出，避免把 `..` 推回根。
                let popped = out.pop();
                if !popped {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `child` 是否在 `parent` 目录内（含自身）。
fn is_within(child: &Path, parent: &Path) -> bool {
    child == parent || child.starts_with(parent)
}

/// glob 匹配（支持 `**` 递归 + `*` / `?`）。
fn glob_matches(pattern: &str, path: &Path) -> bool {
    let pat = match glob::Pattern::new(pattern) {
        Ok(p) => p,
        Err(_) => return false,
    };
    // glob crate 的 Pattern 默认不支持 `**`；对 `**` 做特殊处理：转为匹配任意。
    if pattern.contains("**") {
        // 用递归通配近似：把 `**/` 替换为空后比较后缀，或用 Pattern 匹配各段。
        // 简单稳妥：对 `**` 模式，先尝试直接 Pattern，再尝试 `**` → `*` 替换。
        let collapsed = pattern.replace("**", "*");
        if let Ok(p2) = glob::Pattern::new(&collapsed) {
            return p2.matches_path(path) || pat.matches_path(path);
        }
    }
    pat.matches_path(path)
}

// ═══════════════════════════════════════════════════════════════
// 命令验证
// ═══════════════════════════════════════════════════════════════

fn validate_command_inner(
    cfg: &SandboxConfig,
    cmd: &CommandSpec,
) -> Result<(), SandboxError> {
    // 1. 先对原始 program 做危险程序名检查（如 rm/sudo/chmod/curl|sh）。
    let program = cmd.program.trim();
    if program.is_empty() {
        return Err(SandboxError::CommandBlocked("empty program".into()));
    }

    // 2. 组装完整命令行用于模式匹配（含 unescape 处理，防转义绕过）。
    //    program 也做 unescape（`rm\ -rf` → `rm -rf`），并拆出首个 token 作为 program 名。
    let unescaped_program = unescape_arg(program);
    let (effective_program, inline_args) = split_first_token(&unescaped_program);
    let combined_args: Vec<String> = inline_args
        .into_iter()
        .chain(cmd.args.iter().cloned())
        .collect();
    let normalized = normalize_command_line(&effective_program, &combined_args);

    // 3. 逐个 dangerous pattern 评估（用 effective program + 合并 args）。
    for pat in cfg.dangerous_patterns.iter() {
        if pat.matches(&normalized, &effective_program, &combined_args) {
            return Err(SandboxError::CommandBlocked(format!(
                "command matches dangerous pattern '{}': {}",
                pat.name, normalized
            )));
        }
    }

    debug!(cmd = %normalized, "sandbox command ok");
    Ok(())
}

/// 把 unescape 后的 program 字符串按空白拆出首个 token 与剩余内联 args。
/// 用于处理 `rm\ -rf` 这类把整个命令塞进 program 字段的转义绕过。
fn split_first_token(s: &str) -> (String, Vec<String>) {
    let mut parts = s.split_whitespace();
    let first = parts.next().unwrap_or("").to_string();
    let rest: Vec<String> = parts.map(|s| s.to_string()).collect();
    (first, rest)
}

/// 把 program + args 拼成单行，并对每个 arg 做 unescape 以防转义绕过
/// （对应 §13.3 B1 unescape 修复：`rm\ -rf` / `r"m" -rf` 等变体）。
fn normalize_command_line(program: &str, args: &[String]) -> String {
    let mut parts: Vec<String> = vec![program.to_string()];
    for a in args {
        parts.push(unescape_arg(a));
    }
    parts.join(" ")
}

/// 对单个 arg 做转义归一化：
/// - 去除反斜杠转义（`rm\ -rf` → `rm -rf`）
/// - 去除引号（`'rm'` → `rm`、`"rm"` → `rm`）
/// - 拼接相邻无空格子串（`r"m"` → `rm`）—— 通过去除引号实现
fn unescape_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len());
    let mut chars = arg.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                // 保留下一字符字面值（吃掉反斜杠）。
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '\'' | '"' => {
                // 去除引号字符本身，内容并入。
                continue;
            }
            _ => out.push(c),
        }
    }
    out
}

// ═══════════════════════════════════════════════════════════════
// 网络验证
// ═══════════════════════════════════════════════════════════════

fn validate_network_inner(cfg: &SandboxConfig, target: &str) -> Result<(), SandboxError> {
    if !cfg.network_enabled {
        return Err(SandboxError::NetworkBlocked(format!(
            "network disabled: {}",
            target
        )));
    }

    let host = extract_host(target).ok_or_else(|| {
        SandboxError::NetworkBlocked(format!("cannot parse host from target: {}", target))
    })?;

    // 1. 黑名单优先。
    for d in &cfg.denied_domains {
        if domain_matches(d, &host) {
            return Err(SandboxError::NetworkBlocked(format!(
                "host '{}' matches denied domain '{}'",
                host, d
            )));
        }
    }

    // 2. 白名单 fail-safe：空 = 拒绝全部。
    if cfg.allowed_domains.is_empty() {
        return Err(SandboxError::NetworkBlocked(format!(
            "no allowedDomains configured (fail-safe deny): {}",
            host
        )));
    }
    let allowed = cfg.allowed_domains.iter().any(|d| domain_matches(d, &host));
    if !allowed {
        return Err(SandboxError::NetworkBlocked(format!(
            "host '{}' not in allowedDomains",
            host
        )));
    }

    debug!(host = %host, "sandbox network ok");
    Ok(())
}

/// 从 target（URL 或裸 host）中提取小写 host。
fn extract_host(target: &str) -> Option<String> {
    let t = target.trim();
    if t.is_empty() {
        return None;
    }
    // 去除 scheme。
    let after_scheme = match t.find("://") {
        Some(i) => &t[i + 3..],
        None => t,
    };
    // 取第一个 `/` 或 `?` 之前部分。
    let end = after_scheme
        .find(|c: char| c == '/' || c == '?' || c == '#')
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..end];
    // 去除 userinfo 与 port。
    let host = authority.rsplit('@').next().unwrap_or(authority);
    // port: 仅剥离最后一个 `:数字` 段（避免破坏 IPv6 / 裸 host）。
    let host = match host.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => h,
        _ => host,
    };
    let host = host.trim().to_lowercase();
    if host.is_empty() { None } else { Some(host) }
}

/// 域名匹配：支持精确 + `*.suffix` 通配。
/// - `example.com` 匹配 `example.com`（不含子域）
/// - `*.example.com` 匹配 `foo.example.com`、`a.b.example.com`
fn domain_matches(pattern: &str, host: &str) -> bool {
    let pat = pattern.trim().to_lowercase();
    let host = host.trim().to_lowercase();
    if let Some(suffix) = pat.strip_prefix("*.") {
        // host 必须有至少一个子域前缀；裸根域不被 `*.` 匹配（fail-safe）。
        host.ends_with(&format!(".{}", suffix))
    } else {
        host == pat
    }
}

// ═══════════════════════════════════════════════════════════════
// 平台检测
// ═══════════════════════════════════════════════════════════════

fn detect_platform_profile() -> SandboxProfile {
    #[cfg(target_os = "macos")]
    {
        return SandboxProfile::Seatbelt;
    }
    #[cfg(target_os = "linux")]
    {
        return SandboxProfile::Bubblewrap;
    }
    #[cfg(target_os = "windows")]
    {
        return SandboxProfile::AppContainer;
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        return SandboxProfile::None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp_workdir() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "alfred-sandbox-test-{}-{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&dir).unwrap();
        // 在内部创建一个子目录与文件，供读取测试。
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub").join("a.txt"), "hello").unwrap();
        fs::write(dir.join("root.txt"), "root").unwrap();
        dir
    }

    fn engine_at(dir: &Path) -> DefaultSandboxEngine {
        let mut cfg = SandboxConfig::for_workdir(dir);
        cfg.dangerous_patterns = DangerousPatternSet::with_defaults();
        DefaultSandboxEngine::new(cfg)
    }

    // ── 路径穿越 ──────────────────────────────────────────────

    #[tokio::test]
    async fn rejects_parent_traversal_literal() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let bad = dir.join("..").join("etc").join("passwd");
        let err = eng.validate_path(&bad, AccessMode::Read).await.unwrap_err();
        assert!(matches!(err, SandboxError::PathViolation(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rejects_relative_traversal() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let err = eng
            .validate_path(Path::new("../../etc/passwd"), AccessMode::Read)
            .await
            .unwrap_err();
        assert!(matches!(err, SandboxError::PathViolation(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rejects_escape_via_symlink() {
        let dir = tmp_workdir();
        let outside = std::env::temp_dir().join("alfred-sandbox-outside.txt");
        fs::write(&outside, "secret").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
        }
        let eng = engine_at(&dir);
        // 路径不含 `..`，但 canonicalize 后逃逸 workdir。
        let res = eng.validate_path(&dir.join("link"), AccessMode::Read).await;
        #[cfg(unix)]
        {
            let err = res.unwrap_err();
            assert!(matches!(err, SandboxError::PathViolation(_)));
        }
        #[cfg(not(unix))]
        {
            let _ = res;
        }
        let _ = fs::remove_file(&outside);
        let _ = fs::remove_dir_all(&dir);
    }

    // ── 允许路径 ──────────────────────────────────────────────

    #[tokio::test]
    async fn allows_read_inside_workdir() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        eng.validate_path(&dir.join("root.txt"), AccessMode::Read)
            .await
            .unwrap();
        eng.validate_path(&dir.join("sub").join("a.txt"), AccessMode::Read)
            .await
            .unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn allows_relative_inside_workdir() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        eng.validate_path(Path::new("sub/a.txt"), AccessMode::Read)
            .await
            .unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn write_outside_workdir_rejected() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let outside = std::env::temp_dir().join("alfred-sandbox-out-write.txt");
        let err = eng
            .validate_path(&outside, AccessMode::Write)
            .await
            .unwrap_err();
        assert!(matches!(err, SandboxError::PathViolation(_)));
        let _ = fs::remove_file(&outside);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn denied_paths_override_allow() {
        let dir = tmp_workdir();
        let mut cfg = SandboxConfig::for_workdir(&dir);
        cfg.dangerous_patterns = DangerousPatternSet::with_defaults();
        cfg.denied_paths = vec!["**/secret*".to_string()];
        fs::write(dir.join("secret.txt"), "x").unwrap();
        let eng = DefaultSandboxEngine::new(cfg);
        let err = eng
            .validate_path(&dir.join("secret.txt"), AccessMode::Read)
            .await
            .unwrap_err();
        assert!(matches!(err, SandboxError::PathViolation(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    // ── 危险命令 ──────────────────────────────────────────────

    #[tokio::test]
    async fn blocks_rm_rf() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let cmd = CommandSpec {
            program: "rm".into(),
            args: vec!["-rf".into(), "/".into()],
        };
        let err = eng.validate_command(&cmd).await.unwrap_err();
        assert!(matches!(err, SandboxError::CommandBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn blocks_rm_rf_with_escape() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        // `rm\ -rf` 转义绕过尝试 → unescape 后应被拦截。
        let cmd = CommandSpec {
            program: "rm\\ -rf".into(),
            args: vec!["/".into()],
        };
        let err = eng.validate_command(&cmd).await.unwrap_err();
        assert!(matches!(err, SandboxError::CommandBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn blocks_sudo() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let cmd = CommandSpec {
            program: "sudo".into(),
            args: vec!["ls".into()],
        };
        let err = eng.validate_command(&cmd).await.unwrap_err();
        assert!(matches!(err, SandboxError::CommandBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn blocks_chmod_777() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let cmd = CommandSpec {
            program: "chmod".into(),
            args: vec!["777".into(), "/etc".into()],
        };
        let err = eng.validate_command(&cmd).await.unwrap_err();
        assert!(matches!(err, SandboxError::CommandBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn blocks_curly_brace_expansion() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let cmd = CommandSpec {
            program: "rm".into(),
            args: vec!["-rf".into(), "{/tmp,/var}".into()],
        };
        let err = eng.validate_command(&cmd).await.unwrap_err();
        assert!(matches!(err, SandboxError::CommandBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn allows_safe_command() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let cmd = CommandSpec {
            program: "ls".into(),
            args: vec!["-l".into()],
        };
        eng.validate_command(&cmd).await.unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rejects_empty_program() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let cmd = CommandSpec {
            program: "".into(),
            args: vec![],
        };
        let err = eng.validate_command(&cmd).await.unwrap_err();
        assert!(matches!(err, SandboxError::CommandBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    // ── 域名匹配 ──────────────────────────────────────────────

    #[tokio::test]
    async fn network_disabled_by_default() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let err = eng.validate_network("https://example.com").await.unwrap_err();
        assert!(matches!(err, SandboxError::NetworkBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn network_whitelist_allows_exact() {
        let dir = tmp_workdir();
        let mut cfg = SandboxConfig::for_workdir(&dir);
        cfg.network_enabled = true;
        cfg.allowed_domains = vec!["example.com".into()];
        let eng = DefaultSandboxEngine::new(cfg);
        eng.validate_network("https://example.com/path").await.unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn network_whitelist_rejects_unlisted() {
        let dir = tmp_workdir();
        let mut cfg = SandboxConfig::for_workdir(&dir);
        cfg.network_enabled = true;
        cfg.allowed_domains = vec!["example.com".into()];
        let eng = DefaultSandboxEngine::new(cfg);
        let err = eng.validate_network("https://evil.com").await.unwrap_err();
        assert!(matches!(err, SandboxError::NetworkBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn network_wildcard_subdomain() {
        let dir = tmp_workdir();
        let mut cfg = SandboxConfig::for_workdir(&dir);
        cfg.network_enabled = true;
        cfg.allowed_domains = vec!["*.example.com".into()];
        let eng = DefaultSandboxEngine::new(cfg);
        eng.validate_network("https://api.example.com").await.unwrap();
        eng.validate_network("https://a.b.example.com").await.unwrap();
        // 裸根域不被 `*.` 匹配（fail-safe）。
        let err = eng.validate_network("https://example.com").await.unwrap_err();
        assert!(matches!(err, SandboxError::NetworkBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn network_blacklist_overrides_whitelist() {
        let dir = tmp_workdir();
        let mut cfg = SandboxConfig::for_workdir(&dir);
        cfg.network_enabled = true;
        cfg.allowed_domains = vec!["*.example.com".into()];
        cfg.denied_domains = vec!["evil.example.com".into()];
        let eng = DefaultSandboxEngine::new(cfg);
        let err = eng
            .validate_network("https://evil.example.com")
            .await
            .unwrap_err();
        assert!(matches!(err, SandboxError::NetworkBlocked(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn network_host_extraction_from_bare_url() {
        let host = extract_host("example.com:443/path").unwrap();
        assert_eq!(host, "example.com");
        let host = extract_host("https://user:pass@API.Example.com:8443/x?y=1").unwrap();
        assert_eq!(host, "api.example.com");
    }

    // ── 平台 profile ─────────────────────────────────────────

    #[test]
    fn platform_profile_auto_detected() {
        let dir = tmp_workdir();
        let eng = engine_at(&dir);
        let p = eng.platform_profile();
        // 在测试运行平台上应为已知 profile 之一（非 None 除非陌生平台）。
        #[cfg(target_os = "windows")]
        assert_eq!(p, SandboxProfile::AppContainer);
        #[cfg(target_os = "linux")]
        assert_eq!(p, SandboxProfile::Bubblewrap);
        #[cfg(target_os = "macos")]
        assert_eq!(p, SandboxProfile::Seatbelt);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn platform_profile_override() {
        let dir = tmp_workdir();
        let mut cfg = SandboxConfig::for_workdir(&dir);
        cfg.platform_profile_override = Some(SandboxProfile::None);
        let eng = DefaultSandboxEngine::new(cfg);
        assert_eq!(eng.platform_profile(), SandboxProfile::None);
        let _ = fs::remove_dir_all(&dir);
    }
}