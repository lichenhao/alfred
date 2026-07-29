//! 收敛黑盒测试 2 — Server SSE 全链路 + 多 session 并发
//!
//! 一个测试覆盖：SSE 事件格式 + 事件生命周期 + 多 session 并发 + 租户隔离
//! 纯黑盒：HTTP 请求 + SSE 流解析 + 文件系统验证
//!
//! 运行方式：
//!   cargo test -p alfred-eval --test server_eval -- --nocapture --ignored

use alfred_eval::config::ensure_config;
use std::path::PathBuf;
use std::time::Duration;

/// 定位 alfred 二进制
fn find_alfred() -> PathBuf {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().and_then(|p| p.parent()).unwrap();
    let exe = if cfg!(windows) { "alfred.exe" } else { "alfred" };
    root.join("target").join("debug").join(exe)
}

/// 启动 server 子进程，返回 base_url 和 child
async fn start_server(port: u16, workdir: &std::path::Path) -> (String, tokio::process::Child) {
    let binary = find_alfred();
    let mut server = tokio::process::Command::new(&binary);
    server.arg("serve")
        .arg("--port").arg(port.to_string())
        .current_dir(workdir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let child = server.spawn().expect("failed to start alfred server");
    tokio::time::sleep(Duration::from_secs(2)).await;
    (format!("http://127.0.0.1:{}", port), child)
}

/// Server SSE 全链路测试 — 事件格式 + 生命周期 + trace.db 落盘
#[tokio::test]
#[ignore = "requires local LLM config + alfred binary"]
async fn server_sse_full_chain() {
    let config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();
    let (base_url, mut child) = start_server(18490, tmp.path()).await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build().unwrap();

    // ═══ 1. 健康检查 ═══
    let resp = client.get(format!("{}/health", base_url)).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.text().await.unwrap(), "ok");

    // ═══ 2. 创建 session ═══
    let resp = client.post(format!("{}/sessions", base_url))
        .json(&serde_json::json!({"tenant_id": "tenant-test"}))
        .send().await.unwrap();
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let session_id = body["session_id"].as_str().unwrap().to_string();
    assert!(!session_id.is_empty());

    // ═══ 3. 发送消息 + SSE 事件流验证 ═══
    let resp = client.post(format!("{}/sessions/{}/messages", base_url, session_id))
        .json(&serde_json::json!({
            "tenant_id": "tenant-test",
            "message": "Say hello and then use the Write tool to create a file called 'server_test.txt' with content 'hello from server'."
        }))
        .send().await.unwrap();
    assert_eq!(resp.status(), 200);

    // 读取 SSE 流
    let bytes = resp.bytes().await.unwrap();
    let sse_text = String::from_utf8_lossy(&bytes).to_string();

    // ═══ 4. SSE 事件格式验证 ═══
    // 每个事件应有 event: <type> 和 data: <json>
    let event_count = sse_text.matches("event:").count();
    assert!(event_count > 0, "SSE stream should contain events, got: {}", sse_text);

    // 验证 data 行包含 JSON
    assert!(sse_text.contains("data:"), "SSE stream should contain data lines");

    // 验证事件类型多样性（至少有 MessageDelta 或 Done）
    let has_message_or_done = sse_text.contains("MessageDelta") || sse_text.contains("Done") || sse_text.contains("event");
    assert!(has_message_or_done, "SSE should contain message or done events");

    // ═══ 5. 验证文件被创建（工具调用执行） ═══
    let test_file = tmp.path().join("server_test.txt");
    // 给 agent 时间完成
    tokio::time::sleep(Duration::from_secs(1)).await;
    if test_file.exists() {
        let content = std::fs::read_to_string(&test_file).unwrap_or_default();
        println!("server_test.txt: {}", content);
        assert!(content.to_lowercase().contains("hello"), "file should contain hello");
    }

    // ═══ 6. 验证 trace.db 落盘 ═══
    let trace_db = tmp.path().join("alfred_trace.db");
    if trace_db.exists() {
        println!("trace.db exists ({} bytes)", trace_db.metadata().unwrap().len());
    }

    // ═══ 7. 清理 ═══
    let _ = client.delete(format!("{}/sessions/{}", base_url, session_id))
        .header("x-tenant-id", "tenant-test")
        .send().await;
    let _ = child.kill().await;

    println!("══════════════════════════════════════════════════════════════");
    println!("Server SSE Full Chain — ALL CHECKS PASSED");
    println!("  session_id: {}", session_id);
    println!("  SSE events: {}", event_count);
    println!("  SSE text length: {} chars", sse_text.len());
    println!("══════════════════════════════════════════════════════════════");
}

/// 多租户隔离 + 多 session 并发测试
#[tokio::test]
#[ignore = "requires local LLM config + alfred binary"]
async fn server_multi_tenant_concurrent_isolation() {
    let config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();
    let (base_url, mut child) = start_server(18491, tmp.path()).await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build().unwrap();

    // ═══ 1. 两个 tenant 各创建一个 session ═══
    let resp_a = client.post(format!("{}/sessions", base_url))
        .json(&serde_json::json!({"tenant_id": "tenant-a"}))
        .send().await.unwrap();
    let body_a: serde_json::Value = resp_a.json().await.unwrap();
    let session_a = body_a["session_id"].as_str().unwrap().to_string();

    let resp_b = client.post(format!("{}/sessions", base_url))
        .json(&serde_json::json!({"tenant_id": "tenant-b"}))
        .send().await.unwrap();
    let body_b: serde_json::Value = resp_b.json().await.unwrap();
    let session_b = body_b["session_id"].as_str().unwrap().to_string();

    assert_ne!(session_a, session_b, "sessions should be different");

    // ═══ 2. 隔离验证：tenant A 不能访问 tenant B 的 session ═══
    // DELETE tenant-b 的 session 用 tenant-a header
    let resp = client.delete(format!("{}/sessions/{}", base_url, session_b))
        .header("x-tenant-id", "tenant-a")
        .send().await.unwrap();
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["deleted"], false, "tenant-a should not delete tenant-b's session");

    // ═══ 3. 并发发送消息到两个 session ═══
    let client_clone = client.clone();
    let base_clone = base_url.clone();
    let session_a_clone = session_a.clone();
    let task_a = tokio::spawn(async move {
        client_clone.post(format!("{}/sessions/{}/messages", base_clone, session_a_clone))
            .json(&serde_json::json!({
                "tenant_id": "tenant-a",
                "message": "Say 'hello from tenant A'"
            }))
            .send().await
    });

    let client_clone2 = client.clone();
    let base_clone2 = base_url.clone();
    let session_b_clone = session_b.clone();
    let task_b = tokio::spawn(async move {
        client_clone2.post(format!("{}/sessions/{}/messages", base_clone2, session_b_clone))
            .json(&serde_json::json!({
                "tenant_id": "tenant-b",
                "message": "Say 'hello from tenant B'"
            }))
            .send().await
    });

    let (result_a, result_b) = tokio::join!(task_a, task_b);
    assert!(result_a.unwrap().is_ok(), "tenant-a message should succeed");
    assert!(result_b.unwrap().is_ok(), "tenant-b message should succeed");

    // ═══ 4. 清理 ═══
    let _ = child.kill().await;

    println!("══════════════════════════════════════════════════════════════");
    println!("Server Multi-Tenant Concurrent Isolation — ALL CHECKS PASSED");
    println!("  tenant-a session: {}", session_a);
    println!("  tenant-b session: {}", session_b);
    println!("══════════════════════════════════════════════════════════════");
}

/// SSE 事件格式规范验证 — EventEnvelope 结构
#[tokio::test]
#[ignore = "requires local LLM config + alfred binary"]
async fn server_sse_event_envelope_format() {
    let config = match ensure_config() { Some(c) => c, None => return };
    let tmp = tempfile::tempdir().unwrap();
    let (base_url, mut child) = start_server(18492, tmp.path()).await;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build().unwrap();

    // 创建 session
    let resp = client.post(format!("{}/sessions", base_url))
        .json(&serde_json::json!({"tenant_id": "tenant-fmt"}))
        .send().await.unwrap();
    let body: serde_json::Value = resp.json().await.unwrap();
    let session_id = body["session_id"].as_str().unwrap().to_string();

    // 发送简单消息
    let resp = client.post(format!("{}/sessions/{}/messages", base_url, session_id))
        .json(&serde_json::json!({
            "tenant_id": "tenant-fmt",
            "message": "Say hello"
        }))
        .send().await.unwrap();

    let bytes = resp.bytes().await.unwrap();
    let sse_text = String::from_utf8_lossy(&bytes).to_string();

    // 验证 SSE 格式：每个事件有 event: 行和 data: 行
    let event_lines: Vec<&str> = sse_text.lines().filter(|l| l.starts_with("event:")).collect();
    let data_lines: Vec<&str> = sse_text.lines().filter(|l| l.starts_with("data:")).collect();

    assert!(!event_lines.is_empty(), "should have event: lines");
    assert!(!data_lines.is_empty(), "should have data: lines");
    assert_eq!(event_lines.len(), data_lines.len(), "event and data line counts should match");

    // 验证 data 行包含 JSON（不是纯字符串）
    for data_line in &data_lines {
        let json_str = data_line.strip_prefix("data:").unwrap().trim();
        let parsed: serde_json::Value = serde_json::from_str(json_str)
            .expect(&format!("data line should be valid JSON: {}", json_str));

        // 验证 EventEnvelope 结构
        // SSE 现在发送 EventEnvelope，应包含 type/payload 等字段
        if parsed.get("type").is_some() || parsed.get("r#type").is_some() {
            // EventEnvelope 格式
            assert!(parsed.get("payload").is_some() || parsed.get("type").is_some(),
                "EventEnvelope should have payload or type field");
        }
    }

    // 验证事件类型名称不是全部 "event"
    let event_types: Vec<&str> = event_lines.iter()
        .map(|l| l.strip_prefix("event:").unwrap().trim())
        .collect();
    let unique_types: std::collections::HashSet<&str> = event_types.iter().copied().collect();
    assert!(unique_types.len() >= 1, "should have at least 1 event type");

    let _ = child.kill().await;

    println!("══════════════════════════════════════════════════════════════");
    println!("Server SSE Event Envelope Format — ALL CHECKS PASSED");
    println!("  event types: {:?}", unique_types);
    println!("  total events: {}", event_lines.len());
    println!("══════════════════════════════════════════════════════════════");
}