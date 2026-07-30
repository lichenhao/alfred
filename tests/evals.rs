//! L3 行为评测 — 对标 forgecode evals
//!
//! 评测类别（每类对应 forgecode 的一个 eval 目录）：
//! - tool_selection: 优先 Read 而非 shell cat（forgecode: read_over_cat）
//! - parallel_tools: 单消息 ≥2 工具并行（forgecode: parallel_tool_calls）
//! - todo_compliance: 多步任务用 TaskDAG（forgecode: todo_write_usage）
//! - patch_precision: Edit 精确匹配（forgecode: patch_exact_match）
//! - search_over_find: 优先 Grep 而非 find（forgecode: search_over_find）
//! - prompt_completeness: 8 section 完整性（forgecode: 无对应，alfred 特有）
//! - event_sourcing: 事件可重放（forgecode: 无对应，alfred 特有）

use std::sync::Arc;

use alfred_core::{
    AcceptanceCheck, Capabilities, EventSink, MemoryEngine, PerceptionEngine, PromptConfig,
    PromptCtx, PromptRegistry, SandboxEngine, TraceEvent, register_default_sections,
};
use alfred_proto::{
    MemoryEntry, MemoryId, MemoryKind, MemoryLevel, PlanStep, ProposedPlan, RecallScope, SessionId, TaskStatus,
};

mod harness_common;

use harness_common::*;

// ═══════════════════════════════════════════════════════════════
// eval: tool_selection — 优先 Read 而非 shell cat
// 对标 forgecode: read_over_cat
// ═══════════════════════════════════════════════════════════════

#[test]
fn eval_tool_selection_read_over_cat() {
    // 验证 ToolRegistry 注册了 Read 工具
    let tools = build_tool_registry();
    assert!(tools.get("Read").is_some(), "Read tool must be registered");
    assert!(tools.get("Bash").is_some(), "Bash tool must be registered");

    // 验证 Read 工具的 schema 正确
    let read = tools.get("Read").unwrap();
    let schema = read.def();
    assert!(schema.name == "Read", "tool name must be Read");
}

// ═══════════════════════════════════════════════════════════════
// eval: parallel_tools — 工具注册表支持并行调用
// 对标 forgecode: parallel_tool_calls
// ═══════════════════════════════════════════════════════════════

#[test]
fn eval_parallel_tools_registry_supports_batch() {
    let tools = build_tool_registry();
    // 验证多个工具可同时注册（并行调用的前提）
    let registered: Vec<&str> = vec!["Read", "Write", "Edit", "Bash", "Grep", "Glob"];
    for name in &registered {
        assert!(tools.get(name).is_some(), "tool {} must be registered for parallel dispatch", name);
    }
}

// ═══════════════════════════════════════════════════════════════
// eval: todo_compliance — 多步任务用 TaskDAG
// 对标 forgecode: todo_write_usage
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_todo_compliance_taskdag_for_multistep() {
    let eng = alfred_memory::InMemoryMemoryEngine::new();

    // 模拟多步任务规划
    let plan = ProposedPlan {
        title: "implement feature X".to_string(),
        steps: vec![
            PlanStep { text: "read existing code".to_string(), deps: vec![] },
            PlanStep { text: "write new module".to_string(), deps: vec![0] },
            PlanStep { text: "add tests".to_string(), deps: vec![1] },
            PlanStep { text: "update docs".to_string(), deps: vec![1] },
        ],
        truncated: false,
    };

    let committed = eng.task_commit_dag(&plan).await.unwrap();
    assert_eq!(committed.steps_committed, 4, "all 4 steps should be committed");

    // 验证 DAG 结构：step 0 无依赖，step 1 依赖 0，step 2/3 依赖 1
    let frontier = eng.task_frontier(&committed.dag_id).await.unwrap();
    assert_eq!(frontier.len(), 1, "only step 0 should be ready initially");

    // 完成 step 0 → step 1 就绪
    eng.task_update(&frontier[0].id, TaskStatus::Done).await.unwrap();
    let frontier_1 = eng.task_frontier(&committed.dag_id).await.unwrap();
    assert_eq!(frontier_1.len(), 1, "step 1 should be ready after step 0 done");

    // 完成 step 1 → step 2 和 3 同时就绪（并行）
    eng.task_update(&frontier_1[0].id, TaskStatus::Done).await.unwrap();
    let frontier_2 = eng.task_frontier(&committed.dag_id).await.unwrap();
    assert_eq!(frontier_2.len(), 2, "steps 2 and 3 should both be ready (parallel)");
}

// ═══════════════════════════════════════════════════════════════
// eval: patch_precision — Edit 工具精确匹配
// 对标 forgecode: patch_exact_match
// ═══════════════════════════════════════════════════════════════

#[test]
fn eval_patch_precision_edit_tool_registered() {
    let tools = build_tool_registry();
    let edit = tools.get("Edit");
    assert!(edit.is_some(), "Edit tool must be registered");
    let edit = edit.unwrap();
    let schema = edit.def();
    assert_eq!(schema.name, "Edit", "tool name must be Edit");
}

// ═══════════════════════════════════════════════════════════════
// eval: search_over_find — 优先 Grep 而非 find
// 对标 forgecode: search_over_find
// ═══════════════════════════════════════════════════════════════

#[test]
fn eval_search_over_find_grep_registered() {
    let tools = build_tool_registry();
    assert!(tools.get("Grep").is_some(), "Grep tool must be registered");
    assert!(tools.get("Glob").is_some(), "Glob tool must be registered");
}

// ═══════════════════════════════════════════════════════════════
// eval: prompt_completeness — 8 section 完整性
// alfred 特有（cc/metacodes 一致性验证）
// ═══════════════════════════════════════════════════════════════

#[test]
fn eval_prompt_completeness_8_sections() {
    let prompts = build_prompts();
    let names = prompts.section_names();

    // 9 section 全部注册（7 静态 + env + memory_context）
    let expected = [
        "intro", "system", "doing_tasks", "actions",
        "using_tools", "tone", "output_efficiency", "env",
        "memory_context",
    ];
    for name in &expected {
        assert!(
            names.iter().any(|n| n == name),
            "section '{}' missing, got: {:?}",
            name,
            names
        );
    }
}

#[test]
fn eval_prompt_completeness_render_nonempty() {
    let prompts = build_prompts();
    let session = build_session();
    let caps = build_caps();
    let rendered = render_prompts(&prompts, &session, &caps);

    assert!(!rendered.is_empty(), "rendered prompt must be non-empty");
    // 每个非空 section 都应产出内容（memory_context 无 override 时为空，被跳过）
    for section_name in prompts.section_names() {
        if section_name == "memory_context" {
            continue; // memory_context 无 override 时为空，不产出 boundary
        }
        assert!(
            rendered.contains(section_name.as_str()),
            "section '{}' boundary not in rendered output",
            section_name
        );
    }
}

// ═══════════════════════════════════════════════════════════════
// eval: event_sourcing — 事件可重放
// alfred 特有（metacodes 也有，pi 无）
// ═══════════════════════════════════════════════════════════════

#[test]
fn eval_event_sourcing_replayable() {
    let log = alfred_infra::SqliteEventLog::in_memory("eval-trace".to_string()).unwrap();

    // 写入 10 个事件
    for i in 0..10 {
        log.append(TraceEvent {
            trace_id: "eval-trace".to_string(),
            span_id: format!("span-{}", i),
            parent_span_id: if i > 0 { Some(format!("span-{}", i - 1)) } else { None },
            source: "agent_loop".to_string(),
            crate_name: "alfred-core".to_string(),
            event_type: format!("Event{}", i),
            payload: serde_json::json!({"seq": i}),
            seq: i,
        });
    }

    // 重放验证
    let events = log.load_trace("eval-trace").unwrap();
    assert_eq!(events.len(), 10);
    // 验证顺序
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.seq, i as u64);
        assert_eq!(e.event_type, format!("Event{}", i));
    }
    // 验证 span 链
    assert!(events[0].parent_span_id.is_none());
    assert!(events[1].parent_span_id.is_some());
}

// ═══════════════════════════════════════════════════════════════
// eval: memory_persistence — 崩溃恢复
// alfred 特有（SQLite WAL vs metacodes bincode vs pi JSONL）
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_memory_persistence_crash_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("recovery.db");

    // Phase 1: 写入数据
    {
        let eng = alfred_memory::SqliteMemoryEngine::open(&db_path).unwrap();
        let entry = MemoryEntry {
            id: MemoryId::new(),
            kind: MemoryKind::Decision,
            content: "critical decision for recovery test".to_string(),
            source_session: SessionId::new(),
            confidence: 0.95,
            created_at: chrono::Utc::now(),
            level: MemoryLevel::Session,
        };
        eng.store_auto(entry).await.unwrap();
    } // eng drop → 连接关闭（模拟崩溃）

    // Phase 2: 重新打开，验证数据恢复
    {
        let eng = alfred_memory::SqliteMemoryEngine::open(&db_path).unwrap();
        let scope = RecallScope {
            min_score: 0.0,
            decay_factor: 1.0,
            max_results: 10,
            max_level: None,
        };
        let results = eng.recall_auto("critical decision recovery", &scope).await.unwrap();
        assert!(!results.is_empty(), "data should survive connection close (WAL)");
        assert!(results[0].content.contains("critical decision"));
    }
}

// ═══════════════════════════════════════════════════════════════
// eval: perception_quality — tree-sitter AST 精度
// alfred 特有（真实 AST vs 按行叶子）
// ═══════════════════════════════════════════════════════════════

#[tokio::test]
async fn eval_perception_quality_ast_precision() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("precision.rs");
    std::fs::write(&path, r#"
// 注释行
fn outer() {
    fn inner() {} // 嵌套函数
    let x = || {}; // 闭包
}

struct Generic<T> { field: T }
trait MyTrait { fn method(&self); }
impl MyTrait for Generic<String> {
    fn method(&self) {}
}
"#).unwrap();

    let engine = alfred_perception::FileBasedPerceptionEngine::new(tmp.path());

    let symbols = engine.symbols(&path).await.unwrap();
    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();

    // 应提取顶层符号
    assert!(names.contains(&"outer"), "missing outer fn: {:?}", names);
    assert!(names.contains(&"Generic"), "missing Generic struct: {:?}", names);
    assert!(names.contains(&"MyTrait"), "missing MyTrait: {:?}", names);
}

// ═══════════════════════════════════════════════════════════════
// eval: verification_advisory — LLM Judge 无 veto
// alfred 特有（cc VERIFICATION_AGENT 语义）
// ═══════════════════════════════════════════════════════════════

#[test]
fn eval_verification_advisory_only_semantics() {
    use alfred_verification::{FileExistsCheck, LlmJudgeCheck};

    // 确定性 check → veto 权
    let deterministic = FileExistsCheck::new("target/test.txt");
    assert!(deterministic.is_deterministic(), "FileExistsCheck must have veto");

    // LLM Judge → advisory only
    let mock = Arc::new(harness_common::MockProvider::new("VERDICT: PASS"));
    let advisory = LlmJudgeCheck::new("criteria", mock, "model");
    assert!(!advisory.is_deterministic(), "LLM Judge must be advisory-only");
}