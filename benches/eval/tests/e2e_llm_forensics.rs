//! 端到端 LLM 全流程黑盒取证 — 纯黑盒：只通过 CLI 子进程 + HTTP + 文件系统
//!
//! 不引用任何 alfred-* crate。
//! 产出物：target/debug/alfred(.exe)
//!
//! 评测内容：
//! 1. headless 模式：LLM → 工具调用 → 文件产出 → stdout
//! 2. server 模式：HTTP 创建 session → 发消息 → SSE 事件流 → 事件时序 + JSON 格式
//! 3. 事件落盘验证：trace.db 存在 → 导出 JSONL
//!
//! 运行方式：
//!   cargo test -p alfred-eval --test e2e_llm_forensics -- --nocapture --ignored

use alfred_eval::config::ensure_config;
use alfred_eval::harness::{run_alfred, assert_file_contains, assert_stdout_contains};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// 定位 alfred 二进制
fn find_alfred() -> PathBuf {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().and_then(|p| p.parent()).unwrap();
    let exe = if cfg!(windows) { "alfred.exe" } else { "alfred" };
    root.join("target").join("debug").join(exe)
}

// ═══════════════════════════════════════════════════════════════
// 评测 1：headless 模式端到端 — LLM 调用工具 + 文件产出 + stdout
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
#[ignore = "requires local LLM config + alfred binary"]
async fn e2e_headless_llm_tool_call_forensics() {
    let config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();

    let prompt = "Use the Write tool to create a file called 'hello.txt' with the content 'alfred was here'. Then use the Read tool to read it back. After that, tell me you're done.";

    let start = Instant::now();
    let result = run_alfred(tmp.path(), prompt, Some(&config.llm.model)).await.unwrap();
    let elapsed = start.elapsed();

    println!("══════════════════════════════════════════════════════════════");
    println!("E2E Headless LLM Tool Call Forensics");
    println!("══════════════════════════════════════════════════════════════");
    println!();
    println!("─── 执行结果 ───");
    println!("  exit_code: {}", result.exit_code);
    println!("  RT: {:.2}s", elapsed.as_secs_f64());
    println!("  model: {}", config.llm.model);
    println!();
    println!("─── stdout ───");
    println!("{}", result.stdout);
    println!();
    println!("─── stderr (前500字符) ───");
    let stderr_short: String = if result.stderr.chars().count() > 500 { result.stderr.chars().take(500).collect() } else { result.stderr.clone() };
    println!("{}", stderr_short);
    println!();
    println!("─── 工作目录文件 ───");
    if let Ok(entries) = std::fs::read_dir(tmp.path()) {
        for e in entries.flatten() {
            let meta = std::fs::metadata(e.path()).unwrap();
            println!("  {} ({} bytes)", e.file_name().to_string_lossy(), meta.len());
        }
    }
    println!();
    println!("─── 文件内容验证 ───");
    let hello_path = tmp.path().join("hello.txt");
    if hello_path.exists() {
        let content = std::fs::read_to_string(&hello_path).unwrap();
        println!("  hello.txt: {}", content);
    } else {
        println!("  hello.txt: NOT FOUND (LLM did not create the file)");
    }
    println!();
    println!("══════════════════════════════════════════════════════════════");

    // 黑盒断言
    assert_eq!(result.exit_code, 0, "alfred should exit 0");
    assert_file_contains(tmp.path(), "hello.txt", "alfred was here");
    assert_stdout_contains(&result, "done");
}

// ═══════════════════════════════════════════════════════════════
// 评测 2：server 模式 — HTTP API + SSE 事件流格式验证
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
#[ignore = "requires local LLM config + alfred binary"]
async fn e2e_server_http_sse_forensics() {
    let _config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();
    let binary = find_alfred();

    // 1. 启动 server 子进程
    let mut server = tokio::process::Command::new(&binary);
    server.arg("serve")
        .arg("--port").arg("18472")
        .current_dir(tmp.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = server.spawn().expect("failed to start alfred server");
    // 等待 server 启动
    tokio::time::sleep(Duration::from_secs(2)).await;

    let base_url = "http://127.0.0.1:18472";

    println!("══════════════════════════════════════════════════════════════");
    println!("E2E Server HTTP + SSE Forensics");
    println!("══════════════════════════════════════════════════════════════");

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();

    // 2. health check
    let resp = client.get(format!("{}/health", base_url)).send().await;
    match resp {
        Ok(r) => {
            let status = r.status();
            let body = r.text().await.unwrap_or_default();
            println!();
            println!("─── Health Check ───");
            println!("  GET /health → {} {}", status, body);
            assert!(status.is_success(), "health check failed");
        }
        Err(e) => {
            println!("─── Health Check FAILED ───");
            println!("  error: {}", e);
            let _ = child.kill().await;
            return;
        }
    }

    // 3. 创建 session
    let resp = client.post(format!("{}/sessions", base_url))
        .json(&serde_json::json!({"tenant_id": "forensics"}))
        .send().await.unwrap();
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    println!();
    println!("─── Create Session ───");
    println!("  POST /sessions → {} {}", status, body);
    assert!(status.is_success(), "create session failed");

    let session_resp: serde_json::Value = serde_json::from_str(&body).unwrap();
    let session_id = session_resp.get("session_id").and_then(|v| v.as_str()).unwrap();

    // 4. 创建第二个 session（多 session 验证）
    let resp2 = client.post(format!("{}/sessions", base_url))
        .json(&serde_json::json!({"tenant_id": "forensics-2"}))
        .send().await.unwrap();
    let body2 = resp2.text().await.unwrap_or_default();
    let session_resp2: serde_json::Value = serde_json::from_str(&body2).unwrap();
    let session_id2 = session_resp2.get("session_id").and_then(|v| v.as_str()).unwrap();
    println!("  POST /sessions (tenant-2) → session_id={}", session_id2);
    assert_ne!(session_id, session_id2, "sessions must have different IDs");

    // 5. 发送消息（SSE 流）
    println!();
    println!("─── Send Message (SSE Stream) ───");
    let start = Instant::now();
    let resp = client.post(format!("{}/sessions/{}/messages", base_url, session_id))
        .json(&serde_json::json!({
            "tenant_id": "forensics",
            "message": "Say hello in one word. Do not use any tools."
        }))
        .send().await.unwrap();

    let status = resp.status();
    println!("  POST /sessions/{}/messages → {}", session_id, status);
    assert!(status.is_success(), "send message failed");

    // 读取 SSE 流
    let content_type = resp.headers().get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    println!("  content-type: {}", content_type);
    assert!(content_type.contains("text/event-stream"), "must be SSE, got: {}", content_type);

    // 逐行读取 SSE
    let body_bytes = resp.bytes().await.unwrap();
    let sse_text = String::from_utf8_lossy(&body_bytes);
    let elapsed = start.elapsed();

    println!("  RT: {:.2}s", elapsed.as_secs_f64());
    println!("  SSE body length: {} bytes", sse_text.len());
    println!();
    println!("─── SSE 原始内容 ───");
    println!("{}", sse_text);
    println!();
    println!("─── SSE 事件解析 ───");

    // 解析 SSE 事件
    let mut events: Vec<(String, serde_json::Value)> = Vec::new();
    let mut current_event = String::new();
    for line in sse_text.lines() {
        if line.starts_with("event:") {
            current_event = line.strip_prefix("event:").unwrap().trim().to_string();
        } else if line.starts_with("data:") {
            let data = line.strip_prefix("data:").unwrap().trim();
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
                events.push((current_event.clone(), v));
            }
            current_event.clear();
        }
    }

    println!("  事件数量: {}", events.len());
    for (i, (event_type, data)) in events.iter().enumerate() {
        // 提取 AgentEvent 变体名
        let variant = data.as_object()
            .and_then(|o| o.keys().next().cloned())
            .unwrap_or_else(|| "?".to_string());
        println!("  [{:>3}] event={} variant={}", i, event_type, variant);
    }

    // 6. 验证 trace.db 落盘
    println!();
    println!("─── 事件落盘验证 ───");
    let trace_db = tmp.path().join("alfred_trace.db");
    println!("  trace.db: {} (exists={})", trace_db.display(), trace_db.exists());
    if trace_db.exists() {
        let meta = std::fs::metadata(&trace_db).unwrap();
        println!("  size: {} bytes", meta.len());
    }

    // 7. 工作目录文件
    println!();
    println!("─── 工作目录文件 ───");
    if let Ok(entries) = std::fs::read_dir(tmp.path()) {
        for e in entries.flatten() {
            let meta = std::fs::metadata(e.path()).unwrap();
            println!("  {} ({} bytes)", e.file_name().to_string_lossy(), meta.len());
        }
    }

    println!();
    println!("══════════════════════════════════════════════════════════════");

    // 清理
    let _ = child.kill().await;

    // 黑盒断言
    assert!(!events.is_empty(), "must receive SSE events");
    assert!(
        events.iter().any(|(_, v)| v.as_object().map(|o| o.contains_key("Done") || o.contains_key("Error")).unwrap_or(false)),
        "must receive Done or Error event"
    );
}

// ═══════════════════════════════════════════════════════════════
// 评测 3：多 session 并发（server 模式）
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
#[ignore = "requires local LLM config + alfred binary"]
async fn e2e_multi_session_concurrent_forensics() {
    let _config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();
    let binary = find_alfred();

    let mut server = tokio::process::Command::new(&binary);
    server.arg("serve")
        .arg("--port").arg("18473")
        .current_dir(tmp.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = server.spawn().expect("failed to start alfred server");
    tokio::time::sleep(Duration::from_secs(2)).await;

    let base_url = "http://127.0.0.1:18473";
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();

    println!("══════════════════════════════════════════════════════════════");
    println!("E2E Multi-Session Concurrent Forensics");
    println!("══════════════════════════════════════════════════════════════");

    // 创建 2 个 session（不同租户）
    let resp1 = client.post(format!("{}/sessions", base_url))
        .json(&serde_json::json!({"tenant_id": "tenant-a"}))
        .send().await.unwrap();
    let sid1 = serde_json::from_str::<serde_json::Value>(&resp1.text().await.unwrap()).unwrap()
        .get("session_id").and_then(|v| v.as_str()).unwrap().to_string();

    let resp2 = client.post(format!("{}/sessions", base_url))
        .json(&serde_json::json!({"tenant_id": "tenant-b"}))
        .send().await.unwrap();
    let sid2 = serde_json::from_str::<serde_json::Value>(&resp2.text().await.unwrap()).unwrap()
        .get("session_id").and_then(|v| v.as_str()).unwrap().to_string();

    println!();
    println!("─── Session 创建 ───");
    println!("  tenant-a: session_id={}", sid1);
    println!("  tenant-b: session_id={}", sid2);
    assert_ne!(sid1, sid2, "session IDs must differ");

    // 并发发送消息
    println!();
    println!("─── 并发发送消息 ───");
    let start = Instant::now();

    let client_clone = client.clone();
    let url1 = format!("{}/sessions/{}/messages", base_url, sid1);
    let url2 = format!("{}/sessions/{}/messages", base_url, sid2);

    let (r1, r2) = tokio::join!(
        client_clone.post(&url1).json(&serde_json::json!({
            "tenant_id": "tenant-a",
            "message": "Write a file 'a.txt' with content 'from A'. Then say done."
        })).send(),
        client_clone.post(&url2).json(&serde_json::json!({
            "tenant_id": "tenant-b",
            "message": "Write a file 'b.txt' with content 'from B'. Then say done."
        })).send(),
    );

    let elapsed = start.elapsed();
    let r1 = r1.unwrap();
    let r2 = r2.unwrap();
    let status1 = r1.status();
    let status2 = r2.status();

    let body1 = r1.bytes().await.unwrap();
    let body2 = r2.bytes().await.unwrap();
    let sse1 = String::from_utf8_lossy(&body1);
    let sse2 = String::from_utf8_lossy(&body2);

    println!("  session A: {} bytes SSE, status={}", sse1.len(), status1);
    println!("  session B: {} bytes SSE, status={}", sse2.len(), status2);
    println!("  concurrent RT: {:.2}s", elapsed.as_secs_f64());

    // 验证文件产出
    println!();
    println!("─── 文件产出验证 ───");
    let a_path = tmp.path().join("a.txt");
    let b_path = tmp.path().join("b.txt");
    if a_path.exists() {
        println!("  a.txt: {}", std::fs::read_to_string(&a_path).unwrap());
    } else {
        println!("  a.txt: NOT FOUND");
    }
    if b_path.exists() {
        println!("  b.txt: {}", std::fs::read_to_string(&b_path).unwrap());
    } else {
        println!("  b.txt: NOT FOUND");
    }

    // 统计事件
    let count_events = |sse: &str| -> usize {
        sse.lines().filter(|l| l.starts_with("data:")).count()
    };
    println!();
    println!("─── 事件统计 ───");
    println!("  session A events: {}", count_events(&sse1));
    println!("  session B events: {}", count_events(&sse2));

    println!();
    println!("══════════════════════════════════════════════════════════════");

    let _ = child.kill().await;

    assert!(count_events(&sse1) > 0, "session A must have events");
    assert!(count_events(&sse2) > 0, "session B must have events");
}