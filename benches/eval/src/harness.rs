//! 黑盒评测 harness — 通过子进程调用 `alfred` CLI 二进制
//!
//! 真正的黑盒测试：不引用任何 alfred 内部 crate，只调用编译好的二进制。
//! 验证方式：工作目录中的文件 + stdout 输出。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

/// 一次黑盒评测的运行结果
pub struct EvalResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub workdir: PathBuf,
}

/// 定位 alfred 二进制
///
/// 优先用 `cargo build` 产出的 target/debug/alfred.exe，
/// fallback 到 PATH 中的 alfred。
fn find_alfred_binary() -> PathBuf {
    // workspace root = benches/eval/../../
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir.parent().and_then(|p| p.parent()).unwrap_or(Path::new("."));
    let debug_bin = workspace_root.join("target").join("debug").join(if cfg!(windows) { "alfred.exe" } else { "alfred" });
    if debug_bin.exists() {
        return debug_bin;
    }
    // fallback: assume in PATH
    PathBuf::from("alfred")
}

/// 运行 alfred CLI headless 模式
///
/// - `workdir`: 临时工作目录（LLM 在此目录中操作文件）
/// - `prompt`: 用户 prompt
/// - `model`: 可选模型覆盖
pub async fn run_alfred(
    workdir: &Path,
    prompt: &str,
    model: Option<&str>,
) -> Result<EvalResult, String> {
    let binary = find_alfred_binary();
    let mut cmd = Command::new(&binary);
    cmd.arg("-p").arg(prompt)
        .arg("--cwd").arg(workdir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(workdir);

    if let Some(m) = model {
        cmd.arg("-m").arg(m);
    }

    let output = cmd.output().await
        .map_err(|e| format!("failed to run alfred binary {:?}: {}", binary, e))?;

    Ok(EvalResult {
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        exit_code: output.status.code().unwrap_or(-1),
        workdir: workdir.to_path_buf(),
    })
}

/// 验证工作目录中文件存在且内容包含预期字符串
pub fn assert_file_contains(workdir: &Path, rel_path: &str, expected: &str) {
    let path = workdir.join(rel_path);
    assert!(path.exists(), "file '{}' should exist", rel_path);
    let content = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read '{}': {}", rel_path, e));
    assert!(
        content.contains(expected),
        "file '{}' should contain '{}', got:\n{}",
        rel_path, expected, content
    );
}

/// 验证工作目录中文件存在
pub fn assert_file_exists(workdir: &Path, rel_path: &str) {
    let path = workdir.join(rel_path);
    assert!(path.exists(), "file '{}' should exist", rel_path);
}

/// 验证 stdout 包含预期字符串
pub fn assert_stdout_contains(result: &EvalResult, expected: &str) {
    assert!(
        result.stdout.to_lowercase().contains(&expected.to_lowercase()),
        "stdout should contain '{}', got:\n{}",
        expected, result.stdout
    );
}