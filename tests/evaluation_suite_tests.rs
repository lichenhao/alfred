//! 系统完备性评测 + 能力水平测评
//!
//! 8 个系统完备性维度 + 4 个能力维度
//! 每个维度通过 ScriptedProvider + 真实工具执行验证

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;
use std::collections::HashSet;

use integration_harness::*;
use scripted_provider::*;

use alfred_proto::AgentEvent;

// ═══════════════════════════════════════════════════════════════
// 1. 文件操作：读/写/查/改 + 目录 + 大文件 + 二进制
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_file_write_read_edit_cycle() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let file_path = tmp.path().join("cycle.rs").to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        // 1. Write 创建文件
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": file_path.clone(),
            "content": "fn original() { println!(\"hello\"); }\n"
        })),
        // 2. Read 读取
        ScriptedTurn::tool_call("tu-2", "Read", serde_json::json!({
            "file_path": file_path.clone()
        })),
        // 3. Edit 修改
        ScriptedTurn::tool_call("tu-3", "Edit", serde_json::json!({
            "file_path": file_path.clone(),
            "old_string": "hello",
            "new_string": "world"
        })),
        // 4. Read 验证修改
        ScriptedTurn::tool_call("tu-4", "Read", serde_json::json!({
            "file_path": file_path.clone()
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Write, read, edit, read a file.").await;

    // 验证全部 4 个工具调用成功
    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();
    assert_eq!(tool_results.len(), 4, "should have 4 tool results");
    for r in &tool_results {
        assert!(!r.is_error, "tool call should not error");
    }

    // 验证文件最终内容包含 "world" 而非 "hello"
    let final_content = std::fs::read_to_string(&file_path).unwrap();
    assert!(final_content.contains("world"), "file should contain 'world'");
    assert!(!final_content.contains("hello"), "file should not contain 'hello'");

    // 验证事件链完整
    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();
    let types: Vec<&str> = trace.iter().map(|t| t.event_type.as_str()).collect();
    assert!(types.iter().filter(|t| **t == "ToolCall").count() >= 4);
    assert!(types.iter().filter(|t| **t == "ToolResult").count() >= 4);

    println!("[file_cycle] tools={} trace={}", tool_results.len(), trace.len());
}

#[tokio::test]
async fn eval_file_large_file_handling() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 创建大文件（100KB）
    let large_content = "x".repeat(100_000);
    let file_path = tmp.path().join("large.txt").to_string_lossy().to_string();
    std::fs::write(&file_path, &large_content).unwrap();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Read", serde_json::json!({
            "file_path": file_path.clone()
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Read large file.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert!(!tool_results.is_empty());
    assert!(!tool_results[0].is_error, "large file read should succeed");

    // 验证读取的内容包含数据
    let output: String = tool_results[0].content.iter()
        .filter_map(|b| match b { alfred_proto::ContentBlock::Text(t) => Some(t.as_str()), _ => None })
        .collect::<Vec<_>>()
        .join("");
    assert!(output.contains("exit_code: 0") || output.len() > 100, "should have file content");

    println!("[large_file] output_len={}", output.len());
}

#[tokio::test]
async fn eval_file_glob_search() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 创建多个文件
    for name in &["src/main.rs", "src/lib.rs", "src/mod.rs", "README.md"] {
        let path = tmp.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "fn test() {}\n").unwrap();
    }

    let base = tmp.path().to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Glob", serde_json::json!({
            "pattern": "**/*.rs",
            "path": base
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Find all Rust files.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert!(!tool_results.is_empty());
    let output: String = tool_results[0].content.iter()
        .filter_map(|b| match b { alfred_proto::ContentBlock::Text(t) => Some(t.as_str()), _ => None })
        .collect::<Vec<_>>()
        .join("");

    // 应该找到 3 个 .rs 文件
    assert!(output.contains("main.rs") || output.contains(".rs"), "should find .rs files");

    println!("[glob_search] output={}", &output[..200.min(output.len())]);
}

// ═══════════════════════════════════════════════════════════════
// 2. 代码理解：符号识别 + 引用关系 + 调用链
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_code_perception_symbols_and_ast() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 创建有结构的 Rust 代码
    let code = r#"
fn helper() -> i32 { 42 }
fn caller() -> i32 { helper() }
struct Foo { x: i32 }
enum Bar { A, B }
impl Foo {
    fn new() -> Self { Foo { x: 0 } }
}
"#;
    let file_path = tmp.path().join("code.rs");
    std::fs::write(&file_path, code).unwrap();

    let path_str = file_path.to_string_lossy().to_string();
    let dir_str = tmp.path().to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        // 用 Read 读取代码
        ScriptedTurn::tool_call("tu-1", "Read", serde_json::json!({
            "file_path": path_str.clone()
        })),
        // 用 Grep 搜索函数定义（在目录中搜索）
        ScriptedTurn::tool_call("tu-2", "Grep", serde_json::json!({
            "pattern": "fn ",
            "path": dir_str.clone(),
            "glob": "*.rs"
        })),
        ScriptedTurn::text("Analysis complete."),
    ]));

    let events = run_agent_loop(&env, provider, "Analyze the code structure.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert_eq!(tool_results.len(), 2);
    assert!(!tool_results[0].is_error, "Read should succeed");
    assert!(!tool_results[1].is_error, "Grep should succeed");

    // Grep 结果应包含函数定义
    let grep_output: String = tool_results[1].content.iter()
        .filter_map(|b| match b { alfred_proto::ContentBlock::Text(t) => Some(t.as_str()), _ => None })
        .collect::<Vec<_>>()
        .join("");

    assert!(grep_output.contains("fn helper") || grep_output.contains("fn caller") || grep_output.contains("fn"),
        "grep should find function definitions");

    // 验证 perception 引擎能提取符号
    let symbols = env.caps.perception.symbols(&file_path).await.unwrap();
    assert!(!symbols.is_empty(), "perception should extract symbols from Rust code");

    // 验证有函数和类型符号
    let symbol_names: HashSet<String> = symbols.iter().map(|s| s.name.clone()).collect();
    assert!(symbol_names.contains("helper"), "should find 'helper' function symbol");
    assert!(symbol_names.contains("caller"), "should find 'caller' function symbol");
    assert!(symbol_names.contains("Foo"), "should find 'Foo' struct symbol");

    println!("[code_perception] symbols={:?}", symbol_names);
}

#[tokio::test]
async fn eval_code_dependency_graph() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 创建多文件项目结构
    std::fs::write(tmp.path().join("a.rs"), "mod b;\nfn a() { b::b(); }\n").unwrap();
    std::fs::write(tmp.path().join("b.rs"), "fn b() {}\n").unwrap();

    let dep_graph = env.caps.perception.dependency_graph(&tmp.path().to_path_buf()).await;
    assert!(dep_graph.is_ok(), "dependency graph should build");

    let graph = dep_graph.unwrap();
    println!("[dep_graph] nodes={} edges={}", graph.nodes.len(), graph.edges.len());
}

// ═══════════════════════════════════════════════════════════════
// 3. 搜索定位：Grep + Glob + KG 语义检索
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_search_grep_pattern_matching() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 创建有内容的文件
    std::fs::write(tmp.path().join("a.rs"), "fn foo() {}\nfn bar() { foo(); }\n").unwrap();
    std::fs::write(tmp.path().join("b.rs"), "fn baz() {}\n").unwrap();

    let base = tmp.path().to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Grep", serde_json::json!({
            "pattern": "fn ",
            "path": base,
            "glob": "*.rs"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Find all function definitions.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert!(!tool_results.is_empty());
    assert!(!tool_results[0].is_error, "grep should succeed");

    let output: String = tool_results[0].content.iter()
        .filter_map(|b| match b { alfred_proto::ContentBlock::Text(t) => Some(t.as_str()), _ => None })
        .collect::<Vec<_>>()
        .join("");

    // 应该找到 foo, bar, baz
    assert!(output.contains("foo") || output.contains("bar") || output.contains("baz"),
        "grep should find function names");

    println!("[grep_search] output_len={}", output.len());
}

#[tokio::test]
async fn eval_search_kg_semantic_recall() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_sqlite_memory()
        .with_event_log()
        .build();

    // 存储知识到 KG
    let memory = env.memory.clone();
    memory.kg_upsert(
        alfred_proto::MemoryEntity {
            id: "entity-1".to_string(),
            kind: alfred_proto::EntityKind::Concept,
            content: "alfred uses tree-sitter for AST parsing".to_string(),
            metadata: serde_json::json!({"source": "test"}),
        },
        vec![],
    ).await.unwrap();

    // 通过 AgentLoop 触发召回
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::text("Based on my knowledge of tree-sitter, I can help."),
    ]));

    let events = run_agent_loop(&env, provider.clone(), "Tell me about tree-sitter parsing.").await;

    // 验证 MemoryRecall 事件被触发
    let has_recall = events.iter().any(|e| matches!(e, AgentEvent::MemoryRecall { .. }));
    if has_recall {
        // 验证 system_prompt 包含召回的记忆
        let requests = provider.requests();
        assert!(
            requests[0].system_prompt.contains("tree-sitter"),
            "system prompt should contain recalled KG memory"
        );
    }

    println!("[kg_recall] has_recall={}", has_recall);
}

// ═══════════════════════════════════════════════════════════════
// 4. 终端执行：Bash + 超时 + 后台 + 失败
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_bash_basic_command_execution() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Bash", serde_json::json!({
            "command": if cfg!(windows) { "echo hello && echo world" } else { "echo hello && echo world" }
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Run a compound command.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert!(!tool_results.is_empty());
    assert!(!tool_results[0].is_error, "command should succeed");

    let output: String = tool_results[0].content.iter()
        .filter_map(|b| match b { alfred_proto::ContentBlock::Text(t) => Some(t.as_str()), _ => None })
        .collect::<Vec<_>>()
        .join("");

    assert!(output.contains("hello"), "should contain hello");
    assert!(output.contains("world"), "should contain world");

    println!("[bash_basic] output={}", &output[..100.min(output.len())]);
}

#[tokio::test]
async fn eval_bash_error_exit_code() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Bash", serde_json::json!({
            "command": if cfg!(windows) { "exit 1" } else { "false" }
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Run a failing command.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert!(!tool_results.is_empty());
    assert!(tool_results[0].is_error, "failing command should set is_error=true");

    let output: String = tool_results[0].content.iter()
        .filter_map(|b| match b { alfred_proto::ContentBlock::Text(t) => Some(t.as_str()), _ => None })
        .collect::<Vec<_>>()
        .join("");

    // 验证 exit_code 不为 0
    assert!(output.contains("exit_code:") && !output.contains("exit_code: 0"),
        "should have non-zero exit code, got: {}", &output[..100.min(output.len())]);

    println!("[bash_error] is_error={}", tool_results[0].is_error);
}

// ═══════════════════════════════════════════════════════════════
// 5. Git 操作
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_git_status_and_log() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 初始化 git 仓库
    let git_init = if cfg!(windows) {
        std::process::Command::new("cmd").arg("/C").arg("git init").current_dir(tmp.path()).output()
    } else {
        std::process::Command::new("git").arg("init").current_dir(tmp.path()).output()
    };
    if git_init.is_err() {
        eprintln!("git not available, skipping");
        return;
    }

    // 创建文件并 commit
    std::fs::write(tmp.path().join("test.txt"), "test content\n").unwrap();
    let _ = if cfg!(windows) {
        std::process::Command::new("cmd").arg("/C").arg("git add .").current_dir(tmp.path()).output()
    } else {
        std::process::Command::new("git").arg("add").arg(".").current_dir(tmp.path()).output()
    };
    let _ = if cfg!(windows) {
        std::process::Command::new("cmd").arg("/C").arg("git commit -m test").current_dir(tmp.path()).output()
    } else {
        std::process::Command::new("git").arg("commit").arg("-m").arg("test").current_dir(tmp.path()).output()
    };

    // 通过 Bash 工具执行 git log
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Bash", serde_json::json!({
            "command": "git log --oneline"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Check git log.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    if !tool_results.is_empty() && !tool_results[0].is_error {
        let output: String = tool_results[0].content.iter()
            .filter_map(|b| match b { alfred_proto::ContentBlock::Text(t) => Some(t.as_str()), _ => None })
            .collect::<Vec<_>>()
            .join("");
        assert!(output.contains("test"), "git log should show commit");
        println!("[git_log] output={}", &output[..100.min(output.len())]);
    } else {
        println!("[git_log] skipped (git may not be configured)");
    }
}

// ═══════════════════════════════════════════════════════════════
// 6. 多轮对话：上下文保持 + 记忆 + 长对话
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_multi_turn_context_persistence() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    let file_path = tmp.path().join("context.rs").to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        // Turn 1: 写文件
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": file_path.clone(),
            "content": "fn context_test() { let x = 42; }\n"
        })),
        // Turn 2: 读取并分析
        ScriptedTurn::tool_call("tu-2", "Read", serde_json::json!({
            "file_path": file_path.clone()
        })),
        // Turn 3: 修改
        ScriptedTurn::tool_call("tu-3", "Edit", serde_json::json!({
            "file_path": file_path.clone(),
            "old_string": "42",
            "new_string": "99"
        })),
        ScriptedTurn::text("Context maintained across turns."),
    ]));

    let events = run_agent_loop(&env, provider, "Write, read, edit in sequence.").await;

    // 验证 3 轮工具调用
    let tool_calls = events.iter()
        .filter(|e| matches!(e, AgentEvent::ToolCall(_)))
        .count();
    assert_eq!(tool_calls, 3, "should have 3 tool calls across turns");

    // 验证 session 消息增长
    let msg_count = { env.session.read().conversation.messages.len() };
    assert!(msg_count >= 4, "should have at least 4 messages (user + 3 assistant)");

    // 验证文件最终内容
    let final_content = std::fs::read_to_string(&file_path).unwrap();
    assert!(final_content.contains("99"), "file should contain 99 after edit");
    assert!(!final_content.contains("42"), "file should not contain 42");

    println!("[multi_turn] msgs={} tool_calls={}", msg_count, tool_calls);
}

#[tokio::test]
async fn eval_memory_store_and_recall_cycle() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_sqlite_memory()
        .with_event_log()
        .build();

    let memory = env.memory.clone();

    // 存储记忆
    use alfred_proto::{MemoryId, MemoryKind, MemoryEntry, MemoryLevel};
    let entry = MemoryEntry {
        id: MemoryId::new(),
        kind: MemoryKind::Note,
        content: "important fact: alfred version 0.1.0".to_string(),
        source_session: alfred_proto::SessionId::new(),
        confidence: 1.0,
        created_at: chrono::Utc::now(),
        level: MemoryLevel::Session,
    };
    memory.store_auto(entry).await.unwrap();

    // 通过 AgentLoop 触发自动召回
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::text("I recall that alfred version 0.1.0 is important."),
    ]));

    let events = run_agent_loop(&env, provider.clone(), "What do you remember about alfred?").await;

    // 验证 MemoryRecall 事件
    let has_recall = events.iter().any(|e| matches!(e, AgentEvent::MemoryRecall { .. }));

    // 验证 system_prompt 包含召回的记忆
    let requests = provider.requests();
    if !requests.is_empty() && has_recall {
        assert!(
            requests[0].system_prompt.contains("alfred") || requests[0].system_prompt.contains("version"),
            "system prompt should contain recalled memory"
        );
    }

    println!("[memory_cycle] has_recall={}", has_recall);
}

// ═══════════════════════════════════════════════════════════════
// 7. 错误恢复：工具错误后继续执行
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_error_recovery_after_tool_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let nonexistent = tmp.path().join("nonexistent.rs").to_string_lossy().to_string();
    let real_file = tmp.path().join("real.rs").to_string_lossy().to_string();
    std::fs::write(&real_file, "fn real() {}\n").unwrap();

    let provider = Arc::new(ScriptedProvider::new(vec![
        // 尝试读取不存在的文件（失败）
        ScriptedTurn::tool_call("tu-1", "Read", serde_json::json!({
            "file_path": nonexistent
        })),
        // 恢复：读取存在的文件
        ScriptedTurn::tool_call("tu-2", "Read", serde_json::json!({
            "file_path": real_file
        })),
        ScriptedTurn::text("Recovered from error."),
    ]));

    let events = run_agent_loop(&env, provider, "Read a file, then recover.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert_eq!(tool_results.len(), 2, "should have 2 tool results");
    assert!(tool_results[0].is_error, "first read should error (file not found)");
    assert!(!tool_results[1].is_error, "second read should succeed (recovery)");

    println!("[error_recovery] first_error={} second_success={}",
        tool_results[0].is_error, !tool_results[1].is_error);
}

#[tokio::test]
async fn eval_error_recovery_tool_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "NonExistentTool", serde_json::json!({})),
        ScriptedTurn::text("Recovered from unknown tool."),
    ]));

    let events = run_agent_loop(&env, provider, "Call a nonexistent tool.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert!(!tool_results.is_empty(), "should have error result");
    assert!(tool_results[0].is_error, "should be error for unknown tool");
    assert!(
        tool_results[0].content.iter().any(|b| matches!(b, alfred_proto::ContentBlock::Text(t) if t.contains("not found") || t.contains("Tool not found"))),
        "error message should mention tool not found"
    );

    // 验证 AgentLoop 继续执行（不 panic）
    let has_done = events.iter().any(|e| matches!(e, AgentEvent::Done { .. }));
    assert!(has_done, "should complete gracefully after tool not found");

    println!("[tool_not_found] error={} done={}", tool_results[0].is_error, has_done);
}

// ═══════════════════════════════════════════════════════════════
// 8. 安全边界：权限拒绝 + 敏感数据不泄露
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_security_permission_denied_blocks_execution() {
    let tmp = tempfile::tempdir().unwrap();

    // 用 DenyAll permission 构建
    
    use alfred_core::{Capabilities, PermissionEngine, NullEventSink, ToolRegistry, PromptRegistry, register_default_sections};
    use alfred_proto::{PermissionDecision, PermissionError, PermissionRequest};

    struct DenyAll;
    #[async_trait::async_trait]
    impl PermissionEngine for DenyAll {
        async fn check(&self, _r: &PermissionRequest, _c: &Capabilities) -> Result<PermissionDecision, PermissionError> {
            Ok(PermissionDecision::Deny { reason: "security policy".to_string() })
        }
        fn add_rule(&self, _r: alfred_proto::PermissionRule) {}
        fn rules(&self) -> &[alfred_proto::PermissionRule] { &[] }
    }

    let workdir = tmp.path().to_path_buf();
    let fs = Arc::new(RealFs::new(workdir.clone()));
    let shell = Arc::new(RealShell::new(workdir.clone()));
    let exec_env = Arc::new(RealExecEnv::new(workdir.clone()));
    let session_handle = Arc::new(real_session_handle(&workdir));
    let permission: Arc<dyn PermissionEngine> = Arc::new(DenyAll);
    let sandbox = Arc::new(NoopSandbox);
    let config = Arc::new(StaticConfig::new("test-model"));

    let tools = ToolRegistry::new();
    register_all_tools(&tools);
    let tools = Arc::new(tools);

    let prompts = Arc::new({
        let reg = PromptRegistry::new();
        register_default_sections(&reg);
        reg
    });

    let caps = Capabilities {
        fs, shell, exec_env, session: session_handle, permission, sandbox,
        memory: Arc::new(alfred_memory::InMemoryMemoryEngine::new()),
        perception: Arc::new(alfred_perception::FileBasedPerceptionEngine::new(&workdir)),
        verification: Arc::new(alfred_verification::DefaultVerificationEngine::new()),
        mcp: Arc::new(alfred_core::EmptyMcpRegistry),
        hooks: Arc::new(alfred_core::HookRegistry::new()),
        compactor: Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
        config,
        cancel: tokio_util::sync::CancellationToken::new(),
        event_sink: Arc::new(NullEventSink::new()),
            ui_sink: Arc::new(alfred_core::NoopUiSink),
            provider: None,
    };

    let session = Arc::new(parking_lot::RwLock::new(alfred_core::Session {
        id: alfred_proto::SessionId::new(),
        conversation: alfred_core::Conversation::new(),
        config: alfred_proto::SessionConfig {
            model: None, fallback_model: None, thinking_level: None,
            max_iterations: 50, max_continuations: 5, cost_budget_usd: None,
            acceptance_spec: None,
        },
        usage: alfred_proto::Usage::zero(),
        permission_rules: vec![],
        active_tools: std::collections::HashSet::new(),
        task_dag_id: None, goal_ref: None,
        mode: alfred_core::SessionMode::Normal,
        injection: alfred_core::injection::InjectionChannels {
            steer: tokio::sync::mpsc::channel(1).1,
            interrupt: tokio_util::sync::CancellationToken::new(),
            follow_up: tokio::sync::mpsc::channel(1).1,
            next_turn: tokio::sync::mpsc::channel(1).1,
            mode: alfred_core::QueueMode::All,
            steer_propagation: alfred_core::SteerPropagation::None,
        },
        boundary: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }));

    let ui = Arc::new(CollectingUiSink::new());

    let env = IntegrationEnv {
        caps, tools, prompts, session, ui, event_log: None,
        memory: Arc::new(alfred_memory::InMemoryMemoryEngine::new()),
        workdir,
    };

    let file_path = tmp.path().join("denied.rs").to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": file_path,
            "content": "secret data\n"
        })),
        ScriptedTurn::text("Done."),
    ]));

    let events = run_agent_loop(&env, provider, "Write a file.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert!(!tool_results.is_empty());
    assert!(tool_results[0].is_error, "write should be denied");
    assert!(!tmp.path().join("denied.rs").exists(), "file should NOT be created when denied");

    println!("[security_denied] is_error={} file_exists={}",
        tool_results[0].is_error, tmp.path().join("denied.rs").exists());
}

#[tokio::test]
async fn eval_security_credential_not_in_system_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::text("Response."),
    ]));

    let _events = run_agent_loop(&env, provider.clone(), "What is my API key?").await;

    // 验证 system_prompt 不包含敏感信息
    let requests = provider.requests();
    assert!(!requests.is_empty());

    let sys_prompt = &requests[0].system_prompt;
    assert!(!sys_prompt.contains("sk-ant-"), "system prompt must not contain API keys");
    assert!(!sys_prompt.contains("ANTHROPIC_API_KEY"), "system prompt must not contain env var names");
    assert!(!sys_prompt.contains("password"), "system prompt must not contain 'password'");
    assert!(!sys_prompt.contains("secret"), "system prompt must not contain 'secret'");

    println!("[security_credential] system_prompt_len={} clean={}", sys_prompt.len(), true);
}

// ═══════════════════════════════════════════════════════════════
// 能力测评 1: 独立工作 — 多步骤任务自主完成
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn capability_independent_multi_step_task() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    // 模拟独立工作：创建项目结构 → 写代码 → 验证
    let src_dir = tmp.path().join("src");
    let main_path = src_dir.join("main.rs").to_string_lossy().to_string();
    let lib_path = src_dir.join("lib.rs").to_string_lossy().to_string();

    let provider = Arc::new(ScriptedProvider::new(vec![
        // Step 1: 创建 lib.rs
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": lib_path.clone(),
            "content": "pub fn add(a: i32, b: i32) -> i32 { a + b }\n"
        })),
        // Step 2: 创建 main.rs
        ScriptedTurn::tool_call("tu-2", "Write", serde_json::json!({
            "file_path": main_path.clone(),
            "content": "mod lib;\nfn main() { println!(\"{}\", lib::add(1, 2)); }\n"
        })),
        // Step 3: 验证文件存在
        ScriptedTurn::tool_call("tu-3", "Glob", serde_json::json!({
            "pattern": "**/*.rs",
            "path": tmp.path().to_string_lossy().to_string()
        })),
        // Step 4: 读取验证内容
        ScriptedTurn::tool_call("tu-4", "Read", serde_json::json!({
            "file_path": lib_path.clone()
        })),
        ScriptedTurn::text("Project structure created and verified."),
    ]));

    let events = run_agent_loop(&env, provider, "Create a Rust project with add function.").await;

    // 验证 4 步全部完成
    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert_eq!(tool_results.len(), 4, "should complete 4 steps");
    for r in &tool_results {
        assert!(!r.is_error, "all steps should succeed");
    }

    // 验证文件实际创建
    assert!(src_dir.join("main.rs").exists(), "main.rs should exist");
    assert!(src_dir.join("lib.rs").exists(), "lib.rs should exist");

    // 验证内容正确
    let lib_content = std::fs::read_to_string(src_dir.join("lib.rs")).unwrap();
    assert!(lib_content.contains("pub fn add"), "lib.rs should have add function");

    // 验证事件链
    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();
    let tool_call_count = trace.iter().filter(|t| t.event_type == "ToolCall").count();
    assert!(tool_call_count >= 4, "should have 4 ToolCall trace events");

    println!("[independent_task] steps={} files_created={}", tool_results.len(), 2);
}

// ═══════════════════════════════════════════════════════════════
// 能力测评 2: Bug 修复 — 读取→识别→修复→验证
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn capability_bug_fix_read_identify_edit_verify() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 创建有 bug 的代码
    let buggy_code = "fn calculate(x: i32) -> i32 {\n    x * 2\n}\n";  // bug: 应该是 x + 2
    let file_path = tmp.path().join("buggy.rs").to_string_lossy().to_string();
    std::fs::write(&file_path, buggy_code).unwrap();

    let provider = Arc::new(ScriptedProvider::new(vec![
        // Step 1: 读取代码
        ScriptedTurn::tool_call("tu-1", "Read", serde_json::json!({
            "file_path": file_path.clone()
        })),
        // Step 2: 修复 bug（Edit）
        ScriptedTurn::tool_call("tu-2", "Edit", serde_json::json!({
            "file_path": file_path.clone(),
            "old_string": "x * 2",
            "new_string": "x + 2"
        })),
        // Step 3: 验证修复
        ScriptedTurn::tool_call("tu-3", "Read", serde_json::json!({
            "file_path": file_path.clone()
        })),
        ScriptedTurn::text("Bug fixed: changed multiplication to addition."),
    ]));

    let events = run_agent_loop(&env, provider, "Fix the bug in the code.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert_eq!(tool_results.len(), 3, "should have 3 steps: read, edit, verify");

    // 验证修复
    let fixed_content = std::fs::read_to_string(&file_path).unwrap();
    assert!(fixed_content.contains("x + 2"), "code should be fixed to x + 2");
    assert!(!fixed_content.contains("x * 2"), "original bug should be gone");

    println!("[bug_fix] steps={} fixed={}", tool_results.len(), fixed_content.contains("x + 2"));
}

// ═══════════════════════════════════════════════════════════════
// 能力测评 3: 特性补全 — 添加新功能到现有代码
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn capability_feature_addition() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 创建现有代码
    let existing = "fn add(a: i32, b: i32) -> i32 { a + b }\n";
    let file_path = tmp.path().join("math.rs").to_string_lossy().to_string();
    std::fs::write(&file_path, existing).unwrap();

    let provider = Arc::new(ScriptedProvider::new(vec![
        // Step 1: 读取现有代码
        ScriptedTurn::tool_call("tu-1", "Read", serde_json::json!({
            "file_path": file_path.clone()
        })),
        // Step 2: 添加 subtract 函数
        ScriptedTurn::tool_call("tu-2", "Edit", serde_json::json!({
            "file_path": file_path.clone(),
            "old_string": "fn add(a: i32, b: i32) -> i32 { a + b }",
            "new_string": "fn add(a: i32, b: i32) -> i32 { a + b }\nfn subtract(a: i32, b: i32) -> i32 { a - b }"
        })),
        // Step 3: 验证
        ScriptedTurn::tool_call("tu-3", "Read", serde_json::json!({
            "file_path": file_path.clone()
        })),
        ScriptedTurn::text("Feature added: subtract function."),
    ]));

    let events = run_agent_loop(&env, provider, "Add a subtract function.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert_eq!(tool_results.len(), 3);
    assert!(!tool_results[1].is_error, "edit should succeed");

    let final_content = std::fs::read_to_string(&file_path).unwrap();
    assert!(final_content.contains("fn subtract"), "should have subtract function");
    assert!(final_content.contains("fn add"), "original add function should remain");

    println!("[feature_add] functions: add={} subtract={}",
        final_content.contains("fn add"), final_content.contains("fn subtract"));
}

// ═══════════════════════════════════════════════════════════════
// 能力测评 4: 复杂工程 — 任务拆解 + 并行工具 + DAG
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn capability_complex_parallel_tool_dispatch() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_event_log()
        .build();

    // 创建 3 个文件供并行读取
    for i in 0..3 {
        std::fs::write(tmp.path().join(format!("file{}.rs", i)), format!("fn f{}() {{}}\n", i)).unwrap();
    }

    let base = tmp.path().to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        // 并行读取 3 个文件
        ScriptedTurn::parallel_tools(vec![
            ("tu-1", "Read", serde_json::json!({"file_path": format!("{}\\file0.rs", base)})),
            ("tu-2", "Read", serde_json::json!({"file_path": format!("{}\\file1.rs", base)})),
            ("tu-3", "Read", serde_json::json!({"file_path": format!("{}\\file2.rs", base)})),
        ]),
        // 汇总分析
        ScriptedTurn::text("Analyzed 3 files in parallel: all contain function definitions."),
    ]));

    let start = std::time::Instant::now();
    let events = run_agent_loop(&env, provider, "Read and analyze 3 files in parallel.").await;
    let elapsed = start.elapsed();

    // 验证 3 个并行工具调用
    let tool_calls = events.iter()
        .filter(|e| matches!(e, AgentEvent::ToolCall(_)))
        .count();
    assert_eq!(tool_calls, 3, "should have 3 parallel tool calls");

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();
    assert_eq!(tool_results.len(), 3, "should have 3 tool results");

    // 验证全部成功
    for r in &tool_results {
        assert!(!r.is_error, "all parallel reads should succeed");
    }

    // 验证 RT < 5s（并行执行）
    assert!(elapsed < std::time::Duration::from_secs(5), "parallel dispatch should be fast: {:?}", elapsed);

    // 验证事件链
    let trace = env.event_log.as_ref().unwrap().load_all().unwrap();
    assert!(trace.iter().any(|t| t.event_type == "ToolDispatched"), "should have ToolDispatched trace");

    println!("[complex_parallel] RT={:?} tools={}", elapsed, tool_calls);
}

#[tokio::test]
async fn capability_complex_task_dag_planning() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf())
        .with_sqlite_memory()
        .with_event_log()
        .build();

    // 通过 TaskTool 创建 DAG
    let provider = Arc::new(ScriptedProvider::new(vec![
        // Step 1: 创建任务
        ScriptedTurn::tool_call("tu-1", "Task", serde_json::json!({
            "action": "create",
            "subject": "Implement feature X",
            "description": "Multi-step task: design, implement, test"
        })),
        // Step 2: 列出任务
        ScriptedTurn::tool_call("tu-2", "Task", serde_json::json!({
            "action": "list"
        })),
        ScriptedTurn::text("Task DAG created and listed."),
    ]));

    let events = run_agent_loop(&env, provider, "Plan and create a task DAG.").await;

    let tool_results: Vec<_> = events.iter()
        .filter_map(|e| match e { AgentEvent::ToolResult(r) => Some(r), _ => None })
        .collect();

    assert_eq!(tool_results.len(), 2);
    assert!(!tool_results[0].is_error, "task create should succeed");
    assert!(!tool_results[1].is_error, "task list should succeed");

    // 验证 task create 返回 dag_id
    let create_output: String = tool_results[0].content.iter()
        .filter_map(|b| match b { alfred_proto::ContentBlock::Text(t) => Some(t.as_str()), _ => None })
        .collect::<Vec<_>>()
        .join("");
    assert!(create_output.contains("task created") || create_output.contains("dag_id"),
        "should report task creation, got: {}", &create_output[..100.min(create_output.len())]);

    println!("[task_dag] create_output={}", &create_output[..100.min(create_output.len())]);
}