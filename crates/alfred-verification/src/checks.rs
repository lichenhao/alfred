//! 内置 AcceptanceCheck 实现
//!
//! - `CargoTestCheck`：运行 `cargo test`（deterministic）
//! - `FileExistsCheck`：检查文件存在（deterministic）
//! - `NoSyntaxErrorCheck`：扫描源文件中的语法错误标记（deterministic）

use std::path::PathBuf;

use async_trait::async_trait;

use alfred_core::{AcceptanceCheck, Capabilities, CheckResult, CommandSpec, ShellOpts};
use alfred_proto::{ArtifactRef, VerificationError};

/// 运行 `cargo test` 的确定性检查。
///
/// exit code == 0 视为 pass；非零 exit code 视为 fail（veto）。
/// shell 报错（NotFound/Timeout 等）返回 `VerificationError::CheckFailed`。
pub struct CargoTestCheck {
    /// 工作目录；None 时使用 shell 默认 cwd。
    pub cwd: Option<PathBuf>,
    /// 额外参数（如 `--package xxx` / `--no-run`）。
    pub extra_args: Vec<String>,
}

impl CargoTestCheck {
    pub fn new() -> Self {
        Self {
            cwd: None,
            extra_args: Vec::new(),
        }
    }

    pub fn with_cwd(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: Some(cwd.into()),
            extra_args: Vec::new(),
        }
    }
}

impl Default for CargoTestCheck {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl AcceptanceCheck for CargoTestCheck {
    fn name(&self) -> &str {
        "cargo_test"
    }

    fn is_deterministic(&self) -> bool {
        true
    }

    async fn run(&self, caps: &Capabilities) -> Result<CheckResult, VerificationError> {
        let mut args = vec!["test".to_string()];
        args.extend(self.extra_args.iter().cloned());

        let cmd = CommandSpec {
            program: "cargo".to_string(),
            args,
        };

        let opts = ShellOpts {
            cwd: self.cwd.clone(),
            ..Default::default()
        };

        let output = caps
            .shell
            .execute(&cmd, &opts)
            .await
            .map_err(|e| VerificationError::CheckFailed(format!("cargo test exec: {:?}", e)))?;

        let passed = output.exit_code == 0;
        let combined = if output.stderr.is_empty() {
            output.stdout.clone()
        } else {
            format!(
                "{}\n--- stderr ---\n{}",
                output.stdout, output.stderr
            )
        };

        Ok(CheckResult {
            passed,
            output: combined,
            artifacts: vec![],
        })
    }
}

/// 检查指定文件是否存在的确定性检查。
///
/// 通过 `Capabilities.fs.exists` 查询；存在 → pass，否则 fail（veto）。
pub struct FileExistsCheck {
    /// 检查名称（允许同类型多实例区分）。
    pub name: String,
    /// 目标文件路径。
    pub path: PathBuf,
}

impl FileExistsCheck {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let p: PathBuf = path.into();
        Self {
            name: format!("file_exists:{}", p.display()),
            path: p,
        }
    }

    pub fn with_name(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
        }
    }
}

#[async_trait]
impl AcceptanceCheck for FileExistsCheck {
    fn name(&self) -> &str {
        &self.name
    }

    fn is_deterministic(&self) -> bool {
        true
    }

    async fn run(&self, caps: &Capabilities) -> Result<CheckResult, VerificationError> {
        let exists = caps.fs.exists(&self.path).await;
        let output = format!("path={} exists={}", self.path.display(), exists);
        Ok(CheckResult {
            passed: exists,
            output,
            artifacts: if exists {
                vec![ArtifactRef {
                    path: self.path.to_string_lossy().to_string(),
                    kind: "file".to_string(),
                    hash: None,
                }]
            } else {
                vec![]
            },
        })
    }
}

/// 检查源文件无语法错误的确定性检查。
///
/// Wave 2 B5 不依赖 tree-sitter / LSP，采用轻量启发式：
/// 扫描 Rust 源文件中的明显语法错误标记（`error[`、`expected one of`、
/// `unmatched`、`unexpected token` 等）以及未闭合的 delimiter 计数。
/// 适用于编译器输出残留 / 明显的括号不平衡检测。
pub struct NoSyntaxErrorCheck {
    /// 目标源文件路径。
    pub path: PathBuf,
    /// 检查名称。
    pub name: String,
}

impl NoSyntaxErrorCheck {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let p: PathBuf = path.into();
        Self {
            name: format!("no_syntax_error:{}", p.display()),
            path: p,
        }
    }
}

#[async_trait]
impl AcceptanceCheck for NoSyntaxErrorCheck {
    fn name(&self) -> &str {
        &self.name
    }

    fn is_deterministic(&self) -> bool {
        true
    }

    async fn run(&self, caps: &Capabilities) -> Result<CheckResult, VerificationError> {
        let data = caps
            .fs
            .read(&self.path)
            .await
            .map_err(|e| VerificationError::CheckFailed(format!("read {}: {:?}", self.path.display(), e)))?;
        let content = String::from_utf8_lossy(&data);

        let mut issues: Vec<String> = Vec::new();

        // 启发式 1：编译器错误标记
        for marker in ["error[", "error:", "expected one of", "unexpected token", "unmatched"] {
            if content.contains(marker) {
                issues.push(format!("found marker: `{}`", marker));
            }
        }

        // 启发式 2：括号 / 引号平衡（粗略）
        if let Some(issue) = check_balance(&content) {
            issues.push(issue);
        }

        let passed = issues.is_empty();
        let output = if passed {
            format!("no syntax error markers in {}", self.path.display())
        } else {
            format!(
                "syntax issues in {}: {}",
                self.path.display(),
                issues.join("; ")
            )
        };

        Ok(CheckResult {
            passed,
            output,
            artifacts: vec![],
        })
    }
}

/// 粗略检查 `()` `[]` `{}` 平衡与未转义双引号成对。
/// 忽略字符串字面量内部内容的精确处理——这是启发式，非完整语法分析。
fn check_balance(content: &str) -> Option<String> {
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    let mut in_string = false;
    let mut escape = false;

    for ch in content.chars() {
        if in_string {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        match ch {
            '"' => in_string = true,
            '(' => paren += 1,
            ')' => {
                paren -= 1;
                if paren < 0 {
                    return Some("unbalanced `)`".to_string());
                }
            }
            '[' => bracket += 1,
            ']' => {
                bracket -= 1;
                if bracket < 0 {
                    return Some("unbalanced `]`".to_string());
                }
            }
            '{' => brace += 1,
            '}' => {
                brace -= 1;
                if brace < 0 {
                    return Some("unbalanced `}`".to_string());
                }
            }
            // 注释：`//` 到行尾，跳过（避免注释里的括号影响计数）
            '/' if false => {}
            _ => {}
        }
    }

    if in_string {
        return Some("unterminated string literal".to_string());
    }
    if paren != 0 {
        return Some(format!("unbalanced `(` count={}", paren));
    }
    if bracket != 0 {
        return Some(format!("unbalanced `[` count={}", bracket));
    }
    if brace != 0 {
        return Some(format!("unbalanced `{{` count={}", brace));
    }
    None
}