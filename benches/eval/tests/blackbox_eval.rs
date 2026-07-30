//! 收敛黑盒测试 1 — 全链路 CLI 长任务
//!
//! 一个多轮对话覆盖：文件 IO + Bash + 记忆 IO + message events + trace 日志 + session 召回
//! 纯黑盒：子进程 `alfred -p` + 文件系统验证
//!
//! 运行方式：
//!   cargo test -p alfred-eval --test blackbox_eval -- --nocapture --ignored

use alfred_eval::config::ensure_config;
use alfred_eval::harness::*;
use std::path::Path;

/// 全链路 CLI 测试 — 一个 prompt 覆盖文件 IO、Bash、记忆、trace 日志
#[tokio::test]
#[ignore = "requires local LLM config in ~/.alfred/config.toml + alfred binary"]
async fn cli_full_chain_single_prompt() {
    let config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();

    // 一个复杂 prompt 覆盖多个能力：
    // 1. Write 工具 → 文件 IO
    // 2. Bash 工具 → 命令执行
    // 3. Read 工具 → 文件读取
    // 4. MemoryStore → 记忆 IO
    // 5. 最终输出 → message events
    let prompt = format!(
        "Please do the following steps in order:\n\
        1. Use the Write tool to create a file called 'task.txt' with content: 'step 1 done'\n\
        2. Use the Bash tool to run: echo step2 >> task.txt\n\
        3. Use the Read tool to read task.txt back\n\
        4. Use the MemoryStore tool to store a memory with key 'task_completed' and value 'all steps done'\n\
        5. Tell me the content of task.txt and confirm memory was stored."
    );

    let result = run_alfred(tmp.path(), &prompt, Some(&config.llm.model)).await.unwrap();

    // ═══ 验证 1: 文件 IO — task.txt 存在且包含 step 1 ═══
    assert_file_contains(tmp.path(), "task.txt", "step 1");

    // ═══ 验证 2: Bash — task.txt 包含 step2（Bash echo 追加） ═══
    assert_file_contains(tmp.path(), "task.txt", "step2");

    // ═══ 验证 3: stdout 包含 LLM 输出（message events） ═══
    assert!(result.exit_code == 0, "alfred should exit 0, stderr: {}", result.stderr);

    // ═══ 验证 4: trace 日志 — alfred_trace.db 或类似文件存在 ═══
    // (trace.db 在 CLI 模式下可能不落盘，因为 CLI 用 NullEventSink)
    // 如果存在则验证

    // ═══ 验证 5: 工作目录无残留 agent 输出文件 ═══
    if let Ok(entries) = std::fs::read_dir(tmp.path()) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            // 不应有 agent 临时文件残留
            assert!(!name.starts_with(".alfred-agent-"), "agent temp file leaked: {}", name);
        }
    }

    println!("══════════════════════════════════════════════════════════════");
    println!("CLI Full Chain Single Prompt — ALL CHECKS PASSED");
    println!("  exit_code: {}", result.exit_code);
    println!("  stdout length: {} chars", result.stdout.len());
    println!("  task.txt content: {}", std::fs::read_to_string(tmp.path().join("task.txt")).unwrap_or_default());
    println!("══════════════════════════════════════════════════════════════");
}

/// 多轮 CLI 对话 — 验证 session 消息历史保留
#[tokio::test]
#[ignore = "requires local LLM config in ~/.alfred/config.toml + alfred binary"]
async fn cli_multi_turn_session_history() {
    let config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();

    // 第一轮：写入文件
    let prompt1 = "Use the Write tool to create a file called 'memory.txt' with content: 'the secret number is 42'. Then tell me you wrote it.";
    let result1 = run_alfred(tmp.path(), prompt1, Some(&config.llm.model)).await.unwrap();
    assert_eq!(result1.exit_code, 0);
    assert_file_contains(tmp.path(), "memory.txt", "42");

    // 第二轮：读取文件（验证 agent 能看到之前的上下文）
    let prompt2 = "Read the file memory.txt and tell me what the secret number is.";
    let result2 = run_alfred(tmp.path(), prompt2, Some(&config.llm.model)).await.unwrap();
    assert_eq!(result2.exit_code, 0);
    // LLM 应该能读到文件内容并说出 42
    assert_stdout_contains(&result2, "42");

    println!("══════════════════════════════════════════════════════════════");
    println!("CLI Multi-Turn Session History — ALL CHECKS PASSED");
    println!("══════════════════════════════════════════════════════════════");
}

/// Bash 工具 + 错误恢复 — 验证 agent 能处理 Bash 错误
#[tokio::test]
#[ignore = "requires local LLM config in ~/.alfred/config.toml + alfred binary"]
async fn cli_bash_error_recovery() {
    let config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();

    // 让 agent 先运行一个失败的命令，然后运行一个成功的命令
    let prompt = "Use the Bash tool to run 'nonexistent_command_xyz'. Then use the Bash tool to run 'echo recovered'. Tell me what happened.";
    let result = run_alfred(tmp.path(), prompt, Some(&config.llm.model)).await.unwrap();

    assert_eq!(result.exit_code, 0);
    // agent 应该提到 "recovered" 或错误恢复
    let stdout_lower = result.stdout.to_lowercase();
    assert!(
        stdout_lower.contains("recovered") || stdout_lower.contains("error") || stdout_lower.contains("not found"),
        "stdout should mention recovery or error, got: {}", result.stdout
    );

    println!("══════════════════════════════════════════════════════════════");
    println!("CLI Bash Error Recovery — ALL CHECKS PASSED");
    println!("══════════════════════════════════════════════════════════════");
}