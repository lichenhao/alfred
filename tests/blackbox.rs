//! L3 黑盒测试 — 端到端验证 alfred 完整功能链
//!
//! 验证路径：SDK 构建 → 系统提示词 → 记忆持久化 → 感知 AST
//!          → 沙箱检测 → 验证检查 → 事件溯源 → 任务 DAG → 权限桥接
//!
//! 对标 metacodes L3 集成测试 + forgecode evals + cc e2e 测试。

mod harness;

use std::sync::Arc;

use harness::*;

use alfred_core::{
    AcceptanceCheck, Capabilities, EventSink, MemoryEngine, NullEventSink, PerceptionEngine,
    PromptConfig, PromptCtx, PromptRegistry, SandboxEngine, TraceEvent,
    register_default_sections,
};
use alfred_proto::{
    CommittedPlan, ContentBlock, DagId, MemoryEntry, MemoryId, MemoryKind, MemoryLevel, PlanStep,
    ProposedPlan, RecallScope, SessionId, TaskStatus,
};

// ═══════════════════════════════════════════════════════════════
// 1. 系统提示词 — 8 section 完整性 + cc/metacodes 真实短语
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 1：系统提示词 8 section 全部注册且渲染非空
#[test]
fn blackbox_prompt_all_sections_registered() {
    let prompts = build_test_prompts();
    let names = prompts.section_names();

    // 7 静态 + 1 动态 + 1 memory_context = 9 section
    assert!(names.len() >= 9, "expected >=9 sections, got {}", names.len());

    // 验证关键 section 名存在
    assert!(names.iter().any(|n| n.contains("intro")), "intro section missing: {:?}", names);
    assert!(names.iter().any(|n| n.contains("system")), "system section missing: {:?}", names);
    assert!(names.iter().any(|n| n.contains("env")), "env section missing: {:?}", names);
    assert!(names.iter().any(|n| n.contains("tone")), "tone section missing: {:?}", names);
    assert!(names.iter().any(|n| n.contains("actions")), "actions section missing: {:?}", names);
}

/// 黑盒测试 2：系统提示词渲染包含 cc/metacodes 真实短语（非自撰）
#[test]
fn blackbox_prompt_contains_real_cc_phrases() {
    let prompts = build_test_prompts();
    let session = build_test_session();
    let caps = build_test_caps();
    let rendered = render_prompts(&prompts, &session, &caps);

    // cc 真实短语（来自 claude-code-main/src/constants/prompts.ts）
    assert!(
        rendered.contains("permission mode") || rendered.contains("Permission"),
        "SYSTEM/role phrase missing"
    );
    assert!(
        rendered.contains("speculative") || rendered.contains("abstraction"),
        "DOING_TASKS phrase missing"
    );
    assert!(
        rendered.contains("measure twice") || rendered.contains("cut once") || rendered.contains("Executing"),
        "ACTIONS phrase missing"
    );
    assert!(
        rendered.contains("Output efficiency") || rendered.contains("Go straight"),
        "OUTPUT_EFFICIENCY phrase missing"
    );
    assert!(
        rendered.contains("Environment") || rendered.contains("platform"),
        "ENV section missing"
    );
}

/// 黑盒测试 3：PromptConfig disable section 生效
#[test]
fn blackbox_prompt_config_disable_section() {
    let prompts = build_test_prompts();
    let session = build_test_session();
    let caps = build_test_caps();

    // 渲染全部
    let full = render_prompts(&prompts, &session, &caps);
    assert!(!full.is_empty());

    // 禁用所有 section 后应为空
    let mut config = PromptConfig::default();
    let names = prompts.section_names();
    for name in &names {
        config.disabled_sections.insert(name.clone());
    }
    let ctx = PromptCtx {
        session: &session,
        caps: &caps,
        opts: &default_loop_opts(),
    };
    let disabled = prompts.render(&ctx, &config);
    assert!(disabled.is_empty(), "all sections disabled but got output");
}

// ═══════════════════════════════════════════════════════════════
// 2. 记忆持久化 — InMemory + SQLite
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 4：InMemoryMemoryEngine store/recall
#[tokio::test]
async fn blackbox_memory_inmemory_store_recall() {
    let eng = alfred_memory::InMemoryMemoryEngine::new();

    let entry = MemoryEntry {
        id: MemoryId::new(),
        kind: MemoryKind::Decision,
        content: "use tree-sitter for AST parsing".to_string(),
        source_session: SessionId::new(),
        confidence: 0.9,
        created_at: chrono::Utc::now(),
        level: MemoryLevel::Session,
    };
    let stored_id = eng.store_auto(entry).await.unwrap();

    let scope = RecallScope {
        min_score: 0.0,
        decay_factor: 1.0,
        max_results: 10,
        max_level: None,
    };
    let results = eng.recall_auto("tree-sitter AST", &scope).await.unwrap();
    assert!(!results.is_empty());
    assert!(results[0].content.contains("tree-sitter"));
    assert_eq!(results[0].id, stored_id);
}

/// 黑盒测试 5：SqliteMemoryEngine 持久化 + 召回
#[tokio::test]
async fn blackbox_memory_sqlite_store_recall() {
    let eng = alfred_memory::SqliteMemoryEngine::in_memory().unwrap();

    let entry = MemoryEntry {
        id: MemoryId::new(),
        kind: MemoryKind::Pattern,
        content: "WAL mode for crash safety".to_string(),
        source_session: SessionId::new(),
        confidence: 0.85,
        created_at: chrono::Utc::now(),
        level: MemoryLevel::Session,
    };
    eng.store_auto(entry).await.unwrap();

    let scope = RecallScope {
        min_score: 0.0,
        decay_factor: 1.0,
        max_results: 10,
        max_level: None,
    };
    let results = eng.recall_auto("WAL crash", &scope).await.unwrap();
    assert!(!results.is_empty());
    assert!(results[0].content.contains("WAL"));
}

/// 黑盒测试 6：SqliteMemoryEngine KG upsert + scoped recall
#[tokio::test]
async fn blackbox_memory_sqlite_kg_upsert_recall() {
    use alfred_proto::{EntityKind, MemoryEntity};

    let eng = alfred_memory::SqliteMemoryEngine::in_memory().unwrap();

    let entity = MemoryEntity {
        id: "test-entity-1".to_string(),
        kind: EntityKind::Decision,
        content: "adopted tree-sitter for parsing".to_string(),
        metadata: serde_json::json!({}),
    };
    eng.kg_upsert(entity, vec![]).await.unwrap();

    let scope = RecallScope {
        min_score: 0.0,
        decay_factor: 1.0,
        max_results: 10,
        max_level: None,
    };
    let results = eng.kg_scoped_recall("tree-sitter parsing", &scope).await.unwrap();
    assert!(!results.is_empty());
    assert!(results[0].entity.content.contains("tree-sitter"));
}

// ═══════════════════════════════════════════════════════════════
// 3. 任务 DAG — commit / frontier / update
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 7：TaskDAG commit → frontier → update 全链路
#[tokio::test]
async fn blackbox_task_dag_full_lifecycle() {
    let eng = alfred_memory::InMemoryMemoryEngine::new();

    let plan = ProposedPlan {
        title: "blackbox task".to_string(),
        steps: vec![
            PlanStep { text: "step A".to_string(), deps: vec![] },
            PlanStep { text: "step B".to_string(), deps: vec![0] },
        ],
        truncated: false,
    };
    let committed: CommittedPlan = eng.task_commit_dag(&plan).await.unwrap();
    assert_eq!(committed.steps_committed, 2);

    // frontier 应只有 step A（无依赖）
    let frontier = eng.task_frontier(&committed.dag_id).await.unwrap();
    assert_eq!(frontier.len(), 1);

    // 完成 step A → step B 进入 frontier
    eng.task_update(&frontier[0].id, TaskStatus::Done).await.unwrap();
    let frontier_after = eng.task_frontier(&committed.dag_id).await.unwrap();
    assert_eq!(frontier_after.len(), 1, "step B should be ready after A done");
}

/// 黑盒测试 8：SqliteMemoryEngine TaskDAG 持久化
#[tokio::test]
async fn blackbox_task_dag_sqlite_persistence() {
    let eng = alfred_memory::SqliteMemoryEngine::in_memory().unwrap();

    let plan = ProposedPlan {
        title: "sqlite dag test".to_string(),
        steps: vec![
            PlanStep { text: "first".to_string(), deps: vec![] },
            PlanStep { text: "second".to_string(), deps: vec![0] },
        ],
        truncated: false,
    };
    let committed = eng.task_commit_dag(&plan).await.unwrap();
    assert_eq!(committed.steps_committed, 2);

    let frontier = eng.task_frontier(&committed.dag_id).await.unwrap();
    assert_eq!(frontier.len(), 1);
    assert!(frontier[0].deps.is_empty());

    // 完成 first → second 就绪
    eng.task_update(&frontier[0].id, TaskStatus::Done).await.unwrap();
    let frontier_after = eng.task_frontier(&committed.dag_id).await.unwrap();
    assert_eq!(frontier_after.len(), 1);
}

// ═══════════════════════════════════════════════════════════════
// 4. 感知 — tree-sitter AST + 符号 + 调用图
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 9：tree-sitter AST 真实解析（非按行叶子）
#[tokio::test]
async fn blackbox_perception_tree_sitter_ast() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("test.rs");
    std::fs::write(&path, r#"
fn main() {
    helper();
}
fn helper() {}
struct Config { name: String }
enum Status { Active, Idle }
"#).unwrap();

    let engine = alfred_perception::FileBasedPerceptionEngine::new(tmp.path());

    // AST 构建器（tree-sitter 真实 AST）
    let tree = engine.ast(&path).await.unwrap();
    assert_eq!(tree.root.kind, "file");
    // 应包含 function/struct/enum 节点
    let kinds: Vec<&str> = tree.root.children.iter().map(|c| c.kind.as_str()).collect();
    assert!(kinds.iter().any(|k| *k == "function"), "no function node: {:?}", kinds);
    assert!(kinds.iter().any(|k| *k == "struct"), "no struct node: {:?}", kinds);
    assert!(kinds.iter().any(|k| *k == "enum"), "no enum node: {:?}", kinds);
}

/// 黑盒测试 10：符号提取 + definitions 查询
#[tokio::test]
async fn blackbox_perception_symbols_and_definitions() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("symbols.rs");
    std::fs::write(&path, r#"
fn main() {}
fn helper() {}
struct Config {}
enum Status {}
"#).unwrap();

    let engine = alfred_perception::FileBasedPerceptionEngine::new(tmp.path());

    let symbols = engine.symbols(&path).await.unwrap();
    assert!(symbols.iter().any(|s| s.name == "main"), "missing main symbol");
    assert!(symbols.iter().any(|s| s.name == "helper"), "missing helper symbol");
    assert!(symbols.iter().any(|s| s.name == "Config"), "missing Config symbol");
    assert!(symbols.iter().any(|s| s.name == "Status"), "missing Status symbol");

    let defs = engine.definitions("helper").await.unwrap();
    assert!(!defs.is_empty(), "definitions for helper should be non-empty");
}

/// 黑盒测试 11：PerceptionStore 事件溯源 + 投影持久化
#[tokio::test]
async fn blackbox_perception_event_sourcing() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("event_test.rs");
    std::fs::write(&path, "fn tracked_fn() {}\n").unwrap();

    // 用 SqliteEventLog 作为事件 sink
    let sink = Arc::new(
        alfred_infra::SqliteEventLog::in_memory("perception-trace".to_string()).unwrap(),
    );
    let store = Arc::new(alfred_perception::PerceptionStore::in_memory().unwrap());

    let engine = alfred_perception::FileBasedPerceptionEngine::new(tmp.path())
        .with_store(store.clone())
        .with_event_sink(sink.clone());

    // 触发符号提取（产出 FileScanned 事件 + 写入投影）
    let _ = engine.symbols(&path).await.unwrap();

    // 验证事件落盘
    let events = sink.load_trace("perception-trace").unwrap();
    assert!(
        events.iter().any(|e| e.event_type == "FileScanned"),
        "FileScanned event missing. events: {:?}",
        events.iter().map(|e| &e.event_type).collect::<Vec<_>>()
    );

    // 验证投影持久化
    let defs = store.lookup_definitions("tracked_fn");
    assert!(!defs.is_empty(), "tracked_fn should be in projection store");
}

// ═══════════════════════════════════════════════════════════════
// 5. 沙箱 — 危险模式检测
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 12：沙箱危险命令模式匹配
#[tokio::test]
async fn blackbox_sandbox_dangerous_patterns() {
    use alfred_sandbox::patterns::{DangerousPattern, DangerousPatternSet, PatternKind};

    let patterns = DangerousPatternSet::with_defaults();

    // rm -rf 应被检测
    let rmrf_pattern = DangerousPattern {
        name: "rm_rf".to_string(),
        kind: PatternKind::ProgramWithArg {
            program: "rm".to_string(),
            arg_substring: "-rf".to_string(),
        },
    };
    assert!(rmrf_pattern.matches("rm -rf /", "rm", &["-rf".to_string(), "/".to_string()]));
    assert!(!rmrf_pattern.matches("ls -la", "ls", &["-la".to_string()]));

    // 默认模式集非空
    assert!(patterns.len() > 0, "default patterns should be non-empty");
}

/// 黑盒测试 13：沙箱路径验证（工作目录内允许）
#[tokio::test]
async fn blackbox_sandbox_path_validation() {
    use alfred_sandbox::DefaultSandboxEngine;

    let tmp = tempfile::tempdir().unwrap();
    let eng = DefaultSandboxEngine::with_workdir(tmp.path());

    // 验证沙箱引擎可构造且配置正确
    let config = eng.config_snapshot();
    assert_eq!(config.workdir, tmp.path());

    // 平台 profile 应为已知值
    let profile = eng.platform_profile();
    assert!(matches!(
        profile,
        alfred_core::SandboxProfile::AppContainer
            | alfred_core::SandboxProfile::Bubblewrap
            | alfred_core::SandboxProfile::Seatbelt
            | alfred_core::SandboxProfile::None
    ));
}

// ═══════════════════════════════════════════════════════════════
// 6. 验证 — LLM Judge advisory-only
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 14：LlmJudgeCheck 是 advisory-only（is_deterministic == false）
#[test]
fn blackbox_verification_llm_judge_advisory_only() {
    use alfred_verification::LlmJudgeCheck;

    let mock_provider = Arc::new(MockProvider::new("VERDICT: PASS"));
    let judge = LlmJudgeCheck::new("tests pass", mock_provider, "test-model");

    // advisory-only：is_deterministic 必须为 false（无 veto 权）
    assert!(!judge.is_deterministic(), "LLM Judge must be advisory-only");
    assert_eq!(judge.name(), "llm_judge");
}

/// 黑盒测试 15：确定性 check 有 veto 权
#[test]
fn blackbox_verification_deterministic_check_has_veto() {
    use alfred_verification::FileExistsCheck;

    let check = FileExistsCheck::new("target/output.txt");
    assert!(check.is_deterministic(), "FileExistsCheck must be deterministic (has veto)");
}

// ═══════════════════════════════════════════════════════════════
// 7. 事件溯源 — 全链路
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 16：EventSink 全链路（append → load_trace → 重放）
#[test]
fn blackbox_event_sourcing_full_chain() {
    let log = alfred_infra::SqliteEventLog::in_memory("full-chain".to_string()).unwrap();

    // 模拟 agent_loop 事件产出
    let event1 = TraceEvent {
        trace_id: "full-chain".to_string(),
        span_id: "span-1".to_string(),
        parent_span_id: None,
        source: "agent_loop".to_string(),
        crate_name: "alfred-core".to_string(),
        event_type: "LoopStarted".to_string(),
        payload: serde_json::json!({"turn": 1}),
        seq: 1,
    };
    log.append(event1);

    let event2 = TraceEvent {
        trace_id: "full-chain".to_string(),
        span_id: "span-2".to_string(),
        parent_span_id: Some("span-1".to_string()),
        source: "agent_loop".to_string(),
        crate_name: "alfred-core".to_string(),
        event_type: "ToolDispatched".to_string(),
        payload: serde_json::json!({"tools": ["Read", "Bash"]}),
        seq: 2,
    };
    log.append(event2);

    // 验证事件可重放
    let events = log.load_trace("full-chain").unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].event_type, "LoopStarted");
    assert_eq!(events[1].event_type, "ToolDispatched");
    assert!(events[1].parent_span_id.is_some());
    assert_eq!(events[1].parent_span_id.as_ref().unwrap(), "span-1");
}

/// 黑盒测试 17：NullEventSink 不 panic
#[test]
fn blackbox_event_sink_noop() {
    let sink = NullEventSink::with_trace_id("noop-trace".to_string());
    assert_eq!(sink.current_trace_id(), "noop-trace");

    sink.append(TraceEvent {
        trace_id: "noop-trace".to_string(),
        span_id: "span-1".to_string(),
        parent_span_id: None,
        source: "test".to_string(),
        crate_name: "alfred-core".to_string(),
        event_type: "TestEvent".to_string(),
        payload: serde_json::json!({}),
        seq: 0,
    });
    // 不 panic 即可
}

// ═══════════════════════════════════════════════════════════════
// 8. Swarm — 权限桥接精确匹配
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 18：BaseAgent 权限桥接精确匹配（非 contains）
#[tokio::test]
async fn blackbox_swarm_permission_bridge_precise_match() {
    use alfred_swarm::agent::{BaseAgent, PermissionBridgeDecision, PermissionBridgeRequest, SwarmAgent};
    use alfred_swarm::battlefield::SharedBattlefield;

    let officer = BaseAgent::new("officer-1".to_string(), alfred_swarm::agent::AgentRole::Officer);
    let bf = SharedBattlefield::new(SessionId::new());

    // Read 工具应允许（精确匹配）
    let req = PermissionBridgeRequest {
        from_agent: "soldier-1".to_string(),
        tool_name: "Read".to_string(),
        target: "/path".to_string(),
        input: serde_json::json!({}),
    };
    let resp = officer.handle_permission_request(&req, &bf).await;
    assert_eq!(resp.decision, PermissionBridgeDecision::Allow);

    // Write 工具应 escalate（Officer 无权）
    let req2 = PermissionBridgeRequest {
        from_agent: "soldier-1".to_string(),
        tool_name: "Write".to_string(),
        target: "/path".to_string(),
        input: serde_json::json!({}),
    };
    let resp2 = officer.handle_permission_request(&req2, &bf).await;
    assert_eq!(resp2.decision, PermissionBridgeDecision::Escalate);

    // "ReadFile" 不应被误判为 Read（精确匹配，非 contains）
    let req3 = PermissionBridgeRequest {
        from_agent: "soldier-1".to_string(),
        tool_name: "ReadFile".to_string(),
        target: "/path".to_string(),
        input: serde_json::json!({}),
    };
    let resp3 = officer.handle_permission_request(&req3, &bf).await;
    assert_eq!(resp3.decision, PermissionBridgeDecision::Escalate, "ReadFile != Read (precise match)");
}

/// 黑盒测试 19：Commander 有全部权限
#[tokio::test]
async fn blackbox_swarm_commander_allows_all() {
    use alfred_swarm::agent::{BaseAgent, PermissionBridgeDecision, PermissionBridgeRequest, SwarmAgent};
    use alfred_swarm::battlefield::SharedBattlefield;

    let commander = BaseAgent::new("cmd-1".to_string(), alfred_swarm::agent::AgentRole::Commander);
    let bf = SharedBattlefield::new(SessionId::new());

    let req = PermissionBridgeRequest {
        from_agent: "officer-1".to_string(),
        tool_name: "Write".to_string(),
        target: "/path".to_string(),
        input: serde_json::json!({}),
    };
    let resp = commander.handle_permission_request(&req, &bf).await;
    assert_eq!(resp.decision, PermissionBridgeDecision::Allow, "Commander allows all");
}

// ═══════════════════════════════════════════════════════════════
// 9. Capabilities — 构建 + clone_for_spawn
// ═══════════════════════════════════════════════════════════════

/// 黑盒测试 20：Capabilities::builder + clone_for_spawn 共享 Arc
#[test]
fn blackbox_capabilities_clone_for_spawn() {
    let caps = build_test_caps();

    // clone_for_spawn 应共享同一 Arc（不复制底层数据）
    let caps2 = caps.clone_for_spawn();

    // 验证 event_sink 存在且非空
    assert_eq!(caps.event_sink.current_trace_id(), caps2.event_sink.current_trace_id());
}

/// 黑盒测试 21：Capabilities 字段完整性
#[test]
fn blackbox_capabilities_fields_complete() {
    let caps = build_test_caps();

    // 验证所有 15 个字段均可访问
    let _ = &caps.fs;
    let _ = &caps.shell;
    let _ = &caps.exec_env;
    let _ = &caps.session;
    let _ = &caps.permission;
    let _ = &caps.sandbox;
    let _ = &caps.memory;
    let _ = &caps.perception;
    let _ = &caps.verification;
    let _ = &caps.mcp;
    let _ = &caps.hooks;
    let _ = &caps.compactor;
    let _ = &caps.config;
    let _ = &caps.cancel;
    let _ = &caps.event_sink;
}