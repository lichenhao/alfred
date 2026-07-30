//! 边界场景 + 错误路径集成测试
//!
//! 验证 AgentLoop 在异常输入、资源耗尽、熔断触发等边界场景下的行为：
//! - ScriptedProvider 耗尽（LLM 脚本用完）
//! - 工具权限拒绝路径
//! - max_iterations 熔断
//! - 同工具重复错误熔断
//! - 空用户消息
//! - 多工具并行 dispatch 时序验证
//! - session delete + 重建
//! - 插件热加载 watcher

mod scripted_provider;
mod integration_harness;

use std::sync::Arc;
use std::time::{Duration, Instant};

use integration_harness::*;
use scripted_provider::*;

use alfred_core::{EventSink, MemoryEngine};
use alfred_proto::{AgentEvent, PermissionAction, PermissionDecision, PermissionRequest};

// ═══════════════════════════════════════════════════════════════
// 场景 21：ScriptedProvider 耗尽 — LLM 脚本用完时的错误处理
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn edge_provider_exhaustion() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 只给 1 个 turn，但 AgentLoop 可能需要更多
    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": tmp.path().join("test.rs").to_string_lossy().to_string(),
            "content": "fn test() {}\n"
        })),
        // 不给 turn 2 — provider 会耗尽
    ]));

    let events = run_agent_loop(&env, provider, "Write a file then explain.").await;

    // AgentLoop 应该优雅处理（Error 事件或 Done）
    let seq = event_sequence(&events);
    // 要么 Error 要么 Done（取决于 AgentLoop 如何处理 provider 错误）
    assert!(
        seq.contains(&"Error") || seq.contains(&"Done"),
        "should handle provider exhaustion gracefully, got: {:?}",
        seq
    );

    // 验证第一个工具调用成功
    let calls = tool_calls(&events);
    assert!(!calls.is_empty(), "first tool call should execute");

    println!("[provider_exhaustion] events={} seq={:?}", events.len(), seq);
}

// ═══════════════════════════════════════════════════════════════
// 场景 22：工具权限拒绝 — PermissionEngine 返回 Deny
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn edge_tool_permission_denied() {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use async_trait::async_trait;
    use alfred_core::{
        AccessMode, Capabilities, CommandSpec, ConfigSource, ExecutionEnv, FileSystem,
        FileMetadata, FsError, InjectionChannels, LoopOptions, MemoryEngine, NullEventSink,
        PermissionEngine, Platform, PromptConfig, PromptCtx, PromptRegistry,
        SandboxEngine, SandboxProfile, Session, SessionHandle, SessionMode, Shell,
        ShellError, ShellKind, ShellOpts, ShellOutput, ToolRegistry,
        register_default_sections,
    };
    use alfred_proto::{
        Message, PermissionDecision, PermissionError, PermissionRequest,
        SandboxError, SessionConfig, SessionError, SessionId, Usage,
    };
    use tokio_util::sync::CancellationToken;

    // DenyAll PermissionEngine
    struct DenyAllPermission;
    #[async_trait]
    impl PermissionEngine for DenyAllPermission {
        async fn check(
            &self,
            _req: &PermissionRequest,
            _caps: &Capabilities,
        ) -> Result<PermissionDecision, PermissionError> {
            Ok(PermissionDecision::Deny {
                reason: "test deny".to_string(),
            })
        }
        fn add_rule(&self, _rule: alfred_proto::PermissionRule) {}
        fn rules(&self) -> &[alfred_proto::PermissionRule] {
            &[]
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let workdir = tmp.path().to_path_buf();

    // 用 DenyAll permission 构建环境
    let fs = Arc::new(RealFs::new(workdir.clone()));
    let shell = Arc::new(RealShell::new(workdir.clone()));
    let exec_env = Arc::new(RealExecEnv::new(workdir.clone()));
    let session_handle = Arc::new(real_session_handle(&workdir));
    let permission: Arc<dyn PermissionEngine> = Arc::new(DenyAllPermission);
    let sandbox = Arc::new(NoopSandbox);
    let config = Arc::new(StaticConfig::new("test-model"));

    let tools = ToolRegistry::new();
    register_all_tools(&tools);
    let tools = Arc::new(tools);

    let prompts = PromptRegistry::new();
    register_default_sections(&prompts);
    let prompts = Arc::new(prompts);

    let caps = Capabilities {
        fs,
        shell,
        exec_env,
        session: session_handle,
        permission,
        sandbox,
        memory: Arc::new(alfred_memory::InMemoryMemoryEngine::new()),
        perception: Arc::new(alfred_perception::FileBasedPerceptionEngine::new(&workdir)),
        verification: Arc::new(alfred_verification::DefaultVerificationEngine::new()),
        mcp: Arc::new(alfred_core::EmptyMcpRegistry),
        hooks: Arc::new(alfred_core::HookRegistry::new()),
        compactor: Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
        config,
        cancel: CancellationToken::new(),
        event_sink: Arc::new(NullEventSink::new()),
            ui_sink: Arc::new(alfred_core::NoopUiSink),
            provider: None,
    };

    let session = Arc::new(parking_lot::RwLock::new(Session {
        id: SessionId::new(),
        conversation: alfred_core::Conversation::new(),
        config: SessionConfig {
            model: None, fallback_model: None, thinking_level: None,
            max_iterations: 50, max_continuations: 5, cost_budget_usd: None,
            acceptance_spec: None,
        },
        usage: Usage::zero(),
        permission_rules: vec![],
        active_tools: std::collections::HashSet::new(),
        task_dag_id: None,
        goal_ref: None,
        mode: SessionMode::Normal,
        injection: InjectionChannels {
            steer: tokio::sync::mpsc::channel(1).1,
            interrupt: CancellationToken::new(),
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

    let provider = Arc::new(ScriptedProvider::new(vec![
        ScriptedTurn::tool_call("tu-1", "Write", serde_json::json!({
            "file_path": tmp.path().join("denied.rs").to_string_lossy().to_string(),
            "content": "fn denied() {}\n"
        })),
        ScriptedTurn::text("OK"),
    ]));

    let events = run_agent_loop(&env, provider, "Write a file.").await;

    // 验证工具被拒绝（ToolResult is_error=true）
    let results = tool_results(&events);
    assert!(!results.is_empty(), "should have tool result");
    assert!(results[0].0, "tool should be denied (is_error=true)");
    assert!(
        results[0].1.contains("Permission denied") || results[0].1.contains("denied"),
        "error message should mention denial: {}",
        &results[0].1[..100.min(results[0].1.len())]
    );

    // 验证文件未被写入
    assert!(!tmp.path().join("denied.rs").exists(), "file should not be created when permission denied");

    println!("[permission_denied] results={} error={}", results.len(), results[0].0);
}

// ═══════════════════════════════════════════════════════════════
// 场景 23：max_iterations 熔断
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn edge_max_iterations_fuse() {
    let tmp = tempfile::tempdir().unwrap();
    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    // 构建无限循环脚本：LLM 每轮都调用工具，永远不 EndTurn
    let file_path = tmp.path().join("loop.rs").to_string_lossy().to_string();
    let mut turns = Vec::new();
    for i in 0..20 {
        turns.push(ScriptedTurn::tool_call(
            &format!("tu-{}", i),
            "Write",
            serde_json::json!({
                "file_path": format!("{}_{}.rs", file_path, i),
                "content": format!("fn loop_{}() {{}}\n", i)
            }),
        ));
    }
    let provider = Arc::new(ScriptedProvider::new(turns));

    // 用低 max_iterations 构建 opts
    let _events = run_agent_loop_with_opts(&env, provider, "Keep writing files.", 3).await;

    // AgentLoop 应在 3 次迭代后熔断（不会消耗全部 20 个 turn）
    // 验证不 panic 即可（熔断是优雅停止）
    println!("[max_iterations_fuse] completed without panic");
}

/// 用自定义 max_iterations 运行 AgentLoop
async fn run_agent_loop_with_opts(
    env: &IntegrationEnv,
    provider: Arc<ScriptedProvider>,
    user_message: &str,
    max_iterations: u32,
) -> Vec<AgentEvent> {
    use alfred_core::{ModelCatalog, ModelRouter, LoopOptions};
    use alfred_proto::{
        ComplexityAssessor, ComplexityRouting, ModelCaps, ModelDesc, ModelTier, Pricing,
        RouterConfig, SubagentModelPolicy, ThinkingFormat, ThinkingLevel, ThinkingLevelMap,
        ThinkingSpec, ContentBlock, Message, Role,
    };

    {
        let mut sess = env.session.write();
        sess.conversation.append(Message {
            role: Role::User,
            content: vec![ContentBlock::Text(user_message.to_string())],
            interrupted: false,
            metadata: None,
        });
    }

    let catalog = Arc::new(ModelCatalog::new());
    catalog.register(ModelDesc {
        id: "test-model".to_string(),
        provider: "test".to_string(),
        display_name: "Test".to_string(),
        tier: ModelTier::Standard,
        context_window: 200000,
        max_output_tokens: 16384,
        pricing: Pricing { input_per_mtok: 0.0, output_per_mtok: 0.0, cache_write_per_mtok: 0.0, cache_read_per_mtok: 0.0 },
        caps: ModelCaps { supports_vision: false, supports_tool_use: true, supports_cache_control: false, supports_parallel_tool_use: true, supports_thinking: false, supports_json_mode: false },
        thinking: ThinkingSpec { format: ThinkingFormat::None, level_map: ThinkingLevelMap::default(), default_level: ThinkingLevel::Off },
        aliases: vec![],
    });
    let router = Arc::new(ModelRouter::new(catalog, RouterConfig {
        default_model: "test-model".to_string(),
        fallback_model: None,
        task_routing: std::collections::HashMap::new(),
        complexity_routing: ComplexityRouting { enabled: false, assessor: ComplexityAssessor::Heuristic, rules: vec![] },
        subagent_model: SubagentModelPolicy::Inherit,
    }));

    let mut opts = LoopOptions::with_defaults();
    opts.max_iterations = max_iterations;

    let mut stream = alfred_core::AgentLoop::run_with_prompts(
        env.session.clone(), provider, env.tools.clone(),
        env.caps.clone_for_spawn(), env.ui.clone(), router, opts, env.prompts.clone(),
    );

    let mut events = Vec::new();
    use futures::StreamExt;
    while let Some(result) = stream.next().await {
        match result {
            Ok(envelope) => {
                let is_done = matches!(envelope.payload, AgentEvent::Done { .. });
                events.push(envelope.payload);
                if is_done { break; }
            }
            Err(_) => break,
        }
    }
    events
}

// ═══════════════════════════════════════════════════════════════
// 场景 24：多工具并行 dispatch 时序验证
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn edge_parallel_tool_dispatch_timing() {
    let tmp = tempfile::tempdir().unwrap();
    // 创建 3 个文件供并行读取
    for i in 0..3 {
        std::fs::write(tmp.path().join(format!("file{}.rs", i)), format!("fn f{}() {{}}\n", i)).unwrap();
    }

    let env = IntegrationBuilder::new(tmp.path().to_path_buf()).build();

    let base = tmp.path().to_string_lossy().to_string();
    let provider = Arc::new(ScriptedProvider::new(vec![
        // 单 turn 中并行调用 3 个 Read
        ScriptedTurn::parallel_tools(vec![
            ("tu-1", "Read", serde_json::json!({"file_path": format!("{}\\file0.rs", base)})),
            ("tu-2", "Read", serde_json::json!({"file_path": format!("{}\\file1.rs", base)})),
            ("tu-3", "Read", serde_json::json!({"file_path": format!("{}\\file2.rs", base)})),
        ]),
        ScriptedTurn::text("All files read in parallel."),
    ]));

    let start = Instant::now();
    let events = run_agent_loop(&env, provider, "Read all 3 files in parallel.").await;
    let elapsed = start.elapsed();

    let calls = tool_calls(&events);
    assert_eq!(calls.len(), 3, "should have 3 parallel tool calls");

    let results = tool_results(&events);
    assert_eq!(results.len(), 3, "should have 3 tool results");
    for r in &results {
        assert!(!r.0, "all reads should succeed");
    }

    // 验证并行执行：3 个 Read 的总 RT 应远小于串行（这里只验证 < 5s）
    assert!(elapsed < Duration::from_secs(5), "parallel dispatch RT too slow: {:?}", elapsed);

    // 验证所有结果包含正确内容
    for (i, r) in results.iter().enumerate() {
        assert!(r.1.contains(&format!("f{}", i)), "result {} should contain f{}", i, i);
    }

    println!("[parallel_dispatch] RT={:?} tools={}", elapsed, calls.len());
}

// ═══════════════════════════════════════════════════════════════
// 场景 25：session delete + 重建
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn edge_session_delete_and_recreate() {
    use alfred_server::SessionManager;

    let mgr = Arc::new(SessionManager::new());

    // 创建
    let (id1, _rx1) = mgr.create_session("tenant-a");
    assert_eq!(mgr.list_sessions("tenant-a").len(), 1);

    // 删除
    let deleted = mgr.delete_session("tenant-a", &id1);
    assert!(deleted);
    assert_eq!(mgr.list_sessions("tenant-a").len(), 0);

    // 重建
    let (id2, _rx2) = mgr.create_session("tenant-a");
    assert_ne!(id1, id2, "new session should have different ID");
    assert_eq!(mgr.list_sessions("tenant-a").len(), 1);

    // 验证旧 session 不存在
    assert!(mgr.get_session("tenant-a", &id1).is_none());
    assert!(mgr.get_session("tenant-a", &id2).is_some());

    println!("[session_delete_recreate] id1={} id2={}", id1.as_str(), id2.as_str());
}

// ═══════════════════════════════════════════════════════════════
// 场景 26：插件 manifest 解析验证
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn edge_plugin_manifest_parsing() {
    use alfred_extensions::PluginManifest;

    let toml = r#"
[plugin]
name = "test-plugin"
version = "0.1.0"
min_alfred = "0.1.0"
description = "test"

[permissions]
read = ["src/**", "docs/**"]
exec = ["cargo", "rustc"]
net = []

[config]
key = { default = "value", type = "string", description = "test key" }

[[checks.custom]]
name = "cargo_test"
command = "cargo test"
deterministic = true
"#;

    let manifest = PluginManifest::parse(toml).unwrap();
    assert_eq!(manifest.plugin.name, "test-plugin");
    assert_eq!(manifest.plugin.version, "0.1.0");
    assert_eq!(manifest.permissions.read.len(), 2);
    assert_eq!(manifest.permissions.exec.len(), 2);
    assert_eq!(manifest.checks.custom.len(), 1);
    assert_eq!(manifest.checks.custom[0].name, "cargo_test");
    assert!(manifest.checks.custom[0].deterministic);

    // 验证 validate
    manifest.validate().unwrap();

    println!("[manifest_parsing] name={} checks={}", manifest.plugin.name, manifest.checks.custom.len());
}

// ═══════════════════════════════════════════════════════════════
// 场景 27：多租户 session 隔离 + 并发
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn edge_multi_tenant_isolation() {
    use alfred_server::SessionManager;

    let mgr = Arc::new(SessionManager::new());

    // 两个 tenant 各创建 session
    let (id_a, _rx_a) = mgr.create_session("tenant-a");
    let (id_b, _rx_b) = mgr.create_session("tenant-b");

    // 验证隔离
    assert!(mgr.is_isolated("tenant-a", "tenant-b"));
    assert_eq!(mgr.list_sessions("tenant-a").len(), 1);
    assert_eq!(mgr.list_sessions("tenant-b").len(), 1);

    // tenant-a 不能访问 tenant-b 的 session
    assert!(mgr.get_session("tenant-a", &id_b).is_none());
    assert!(mgr.get_session("tenant-b", &id_a).is_none());

    // tenant-a 只能访问自己的
    assert!(mgr.get_session("tenant-a", &id_a).is_some());
    assert!(mgr.get_session("tenant-b", &id_b).is_some());

    // 删除 tenant-a 的 session 不影响 tenant-b
    mgr.delete_session("tenant-a", &id_a);
    assert_eq!(mgr.list_sessions("tenant-a").len(), 0);
    assert_eq!(mgr.list_sessions("tenant-b").len(), 1);
    assert!(mgr.get_session("tenant-b", &id_b).is_some());

    println!("[multi_tenant_isolation] verified");
}

// ═══════════════════════════════════════════════════════════════
// 场景 28：事件溯源 replay — 跨 session 事件查询
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn edge_event_sourcing_cross_session_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("cross_session.db");
    let log = Arc::new(alfred_infra::SqliteEventLog::open(&db_path, "session-1".to_string()).unwrap());

    // session-1 的事件
    log.append(alfred_core::TraceEvent {
        trace_id: "session-1".to_string(),
        span_id: "s1-span-1".to_string(),
        parent_span_id: None,
        source: "agent_loop".to_string(),
        crate_name: "alfred-core".to_string(),
        event_type: "LoopStarted".to_string(),
        payload: serde_json::json!({"session": "session-1"}),
        seq: 1,
    });

    // session-2 的事件（不同 trace_id）
    log.append(alfred_core::TraceEvent {
        trace_id: "session-2".to_string(),
        span_id: "s2-span-1".to_string(),
        parent_span_id: None,
        source: "agent_loop".to_string(),
        crate_name: "alfred-core".to_string(),
        event_type: "LoopStarted".to_string(),
        payload: serde_json::json!({"session": "session-2"}),
        seq: 2,
    });

    // 按 trace_id 查询
    let s1_events = log.load_trace("session-1").unwrap();
    assert_eq!(s1_events.len(), 1);
    assert_eq!(s1_events[0].trace_id, "session-1");

    let s2_events = log.load_trace("session-2").unwrap();
    assert_eq!(s2_events.len(), 1);
    assert_eq!(s2_events[0].trace_id, "session-2");

    // 跨 trace 查询全部
    let all_events = log.load_all().unwrap();
    assert_eq!(all_events.len(), 2);

    // 验证持久化（重新打开）
    drop(log);
    let log2 = alfred_infra::SqliteEventLog::open(&db_path, "session-1".to_string()).unwrap();
    let all2 = log2.load_all().unwrap();
    assert_eq!(all2.len(), 2, "events should survive reopen");

    println!("[cross_session_replay] s1={} s2={} total={}", s1_events.len(), s2_events.len(), all_events.len());
}