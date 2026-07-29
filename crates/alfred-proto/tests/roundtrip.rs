//! serde + bincode roundtrip 测试
//!
//! 验证所有 proto 类型在 JSON (serde_json) 和 bincode 两种序列化格式下都能正确往返。

use alfred_proto::*;
use chrono::Utc;

/// 辅助：JSON roundtrip
fn json_roundtrip<T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(
    val: &T,
) {
    let json = serde_json::to_string(val).expect("serialize to JSON");
    let back: T = serde_json::from_str(&json).expect("deserialize from JSON");
    assert_eq!(val, &back, "JSON roundtrip mismatch");
}

/// 辅助：bincode roundtrip
/// 注意：含 serde_json::Value 字段的类型不能用 bincode（AnyNotSupported）。
/// 仅对纯数据类型调用此函数。
fn bincode_roundtrip<
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
>(
    val: &T,
) {
    let cfg = bincode::config::standard();
    let bytes = bincode::serde::encode_to_vec(val, cfg).expect("serialize to bincode");
    let (back, _): (T, usize) =
        bincode::serde::decode_from_slice(&bytes, cfg).expect("deserialize from bincode");
    assert_eq!(val, &back, "bincode roundtrip mismatch");
}

/// 辅助：仅 JSON roundtrip（用于含 serde_json::Value 的类型）
fn json_only_roundtrip<
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
>(
    val: &T,
) {
    json_roundtrip(val);
}

#[test]
fn test_message_roundtrip() {
    let msg = Message {
        role: Role::Assistant,
        content: vec![
            ContentBlock::Text("Hello".to_string()),
            ContentBlock::ToolUse {
                id: "tu_1".to_string(),
                name: "search".to_string(),
                input: serde_json::json!({"query": "rust"}),
            },
            ContentBlock::ToolResult {
                tool_use_id: "tu_1".to_string(),
                content: vec![ContentBlock::Text("result".to_string())],
                is_error: false,
            },
            ContentBlock::Thinking("thinking...".to_string()),
        ],
        interrupted: false,
        metadata: Some(MessageMetadata {
            usage: Some(Usage::zero()),
            subagent_session_id: None,
            large_result_ref: None,
            model: Some("claude-sonnet-4".to_string()),
            thinking_level: Some(ThinkingLevel::Medium),
        }),
    };
    json_only_roundtrip(&msg);
}

#[test]
fn test_agent_event_roundtrip() {
    let events = vec![
        AgentEvent::MessageStart { role: Role::User },
        AgentEvent::MessageDelta { text: "Hello".to_string() },
        AgentEvent::MessageStop,
        AgentEvent::Usage(Usage {
            input_tokens: 100,
            output_tokens: 50,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cost_usd: 0.001,
        }),
        AgentEvent::Done { evidence: None },
        AgentEvent::Error {
            class: ErrorClass::Irreversible,
            message: "fatal".to_string(),
            context: serde_json::json!({}),
        },
    ];
    for ev in &events {
        json_only_roundtrip(ev);
    }
}

#[test]
fn test_tool_types_roundtrip() {
    let def = ToolDefinition {
        name: "read_file".to_string(),
        description: "Read a file".to_string(),
        input_schema: serde_json::json!({"type": "object"}),
    };
    json_only_roundtrip(&def);

    let result = ToolResult {
        tool_use_id: "tu_1".to_string(),
        content: vec![ContentBlock::Text("content".to_string())],
        is_error: false,
        tool_updates: vec![ToolUpdate::Remove("old_tool".to_string())],
        metadata: None,
    };
    json_only_roundtrip(&result);
}

#[test]
fn test_permission_types_roundtrip() {
    let req = PermissionRequest {
        tool_name: "write_file".to_string(),
        scope: PermissionScope::Write,
        target: "/tmp/test.txt".to_string(),
        input: serde_json::json!({"path": "/tmp/test.txt"}),
    };
    json_only_roundtrip(&req);

    let rule = PermissionRule {
        scope: PermissionScope::Read,
        pattern: "*.rs".to_string(),
        decision: PermissionDecision::Allow,
        source: "config".to_string(),
    };
    json_roundtrip(&rule);
    bincode_roundtrip(&rule);
}

#[test]
fn test_ui_request_response_roundtrip() {
    let req = UiRequest::PermissionAsk(PermissionAskRequest {
        tool_name: "exec".to_string(),
        scope: PermissionScope::Exec,
        target: "rm -rf /".to_string(),
        input: serde_json::json!({}),
        risk_level: RiskLevel::Critical,
        options: vec![PermissionOption {
            label: "Deny".to_string(),
            action: PermissionAction::DenyOnce,
            is_default: true,
        }],
    });
    json_only_roundtrip(&req);

    let resp = UiResponse::Cancelled {
        reason: CancelReason::Timeout,
    };
    json_only_roundtrip(&resp);
}

#[test]
fn test_session_types_roundtrip() {
    let id = SessionId::new();
    json_roundtrip(&id);
    bincode_roundtrip(&id);

    let meta = SessionMeta {
        id: SessionId::new(),
        title: "Test session".to_string(),
        created_at: Utc::now(),
        updated_at: Utc::now(),
        mode: SessionModeSnapshot::Normal,
        message_count: 10,
        total_tokens: 5000,
    };
    json_roundtrip(&meta);
    bincode_roundtrip(&meta);

    let config = SessionConfig {
        model: Some("claude-sonnet-4".to_string()),
        fallback_model: None,
        thinking_level: Some(ThinkingLevel::High),
        max_iterations: 100,
        max_continuations: 10,
        cost_budget_usd: Some(10.0),
        acceptance_spec: None,
    };
    json_roundtrip(&config);
    bincode_roundtrip(&config);
}

#[test]
fn test_usage_roundtrip() {
    let usage = Usage {
        input_tokens: 1500,
        output_tokens: 800,
        cache_read_tokens: 200,
        cache_write_tokens: 100,
        cost_usd: 0.05,
    };
    json_roundtrip(&usage);
    bincode_roundtrip(&usage);

    let budget = TokenBudget {
        context_window: 200000,
        max_output_tokens: 16384,
        effective_limit: 183616,
        task_budget_remaining: 150000,
    };
    json_roundtrip(&budget);
    bincode_roundtrip(&budget);
}

#[test]
fn test_stream_types_roundtrip() {
    let chunk = StreamChunk::ToolUseComplete {
        id: "tu_1".to_string(),
        name: "search".to_string(),
        input: serde_json::json!({"q": "test"}),
    };
    json_only_roundtrip(&chunk);

    let reason = StopReason::EndTurn;
    json_roundtrip(&reason);
    bincode_roundtrip(&reason);
}

#[test]
fn test_model_types_roundtrip() {
    let desc = ModelDesc {
        id: "claude-sonnet-4".to_string(),
        provider: "anthropic".to_string(),
        display_name: "Claude Sonnet 4".to_string(),
        tier: ModelTier::Standard,
        context_window: 200000,
        max_output_tokens: 16384,
        pricing: Pricing {
            input_per_mtok: 3.0,
            output_per_mtok: 15.0,
            cache_write_per_mtok: 3.75,
            cache_read_per_mtok: 0.3,
        },
        caps: ModelCaps {
            supports_vision: true,
            supports_tool_use: true,
            supports_cache_control: true,
            supports_parallel_tool_use: true,
            supports_thinking: true,
            supports_json_mode: false,
        },
        thinking: ThinkingSpec {
            format: ThinkingFormat::AnthropicReasoningEffort,
            level_map: ThinkingLevelMap::default(),
            default_level: ThinkingLevel::Medium,
        },
        aliases: vec!["sonnet".to_string()],
    };
    json_roundtrip(&desc);
    bincode_roundtrip(&desc);

    let params = ThinkingParams::Anthropic {
        effort: "high".to_string(),
    };
    json_roundtrip(&params);
    bincode_roundtrip(&params);
}

#[test]
fn test_error_types_roundtrip() {
    let err = ErrorKind::Provider(ProviderError::RateLimit {
        retry_after_ms: Some(5000),
    });
    json_roundtrip(&err);
    bincode_roundtrip(&err);

    let class = ErrorClass::Retryable {
        backoff: Backoff::Exponential {
            base_ms: 500,
            cap_ms: 32000,
        },
        max_retries: 10,
    };
    json_roundtrip(&class);
    bincode_roundtrip(&class);
}

#[test]
fn test_task_types_roundtrip() {
    let plan = ProposedPlan {
        title: "Implement feature X".to_string(),
        steps: vec![
            PlanStep {
                text: "Step 1".to_string(),
                deps: vec![],
            },
            PlanStep {
                text: "Step 2".to_string(),
                deps: vec![0],
            },
        ],
        truncated: false,
    };
    json_roundtrip(&plan);
    bincode_roundtrip(&plan);

    let task_id = TaskId::new();
    json_roundtrip(&task_id);
    bincode_roundtrip(&task_id);
}

#[test]
fn test_memory_types_roundtrip() {
    let entry = MemoryEntry {
        id: MemoryId::new(),
        kind: MemoryKind::Decision,
        content: "Use async-trait for core traits".to_string(),
        source_session: SessionId::new(),
        confidence: 0.95,
        created_at: Utc::now(),
        level: MemoryLevel::Session,
    };
    json_roundtrip(&entry);
    bincode_roundtrip(&entry);

    let entity = MemoryEntity {
        id: "ent_1".to_string(),
        kind: EntityKind::Pattern,
        content: "Factory pattern".to_string(),
        metadata: serde_json::json!({}),
    };
    json_only_roundtrip(&entity);
}

#[test]
fn test_verification_types_roundtrip() {
    let spec = AcceptanceSpec {
        criteria: vec![Criterion {
            description: "All tests pass".to_string(),
            check_name: "cargo_test".to_string(),
            required: true,
        }],
        judge: None,
        verification_agent: true,
    };
    json_roundtrip(&spec);
    bincode_roundtrip(&spec);

    let result = VerificationResult::Pass {
        evidence: vec![Evidence {
            check_name: "cargo_test".to_string(),
            passed: true,
            output: "All tests passed".to_string(),
            artifacts: vec![],
        }],
    };
    json_roundtrip(&result);
    bincode_roundtrip(&result);
}

#[test]
fn test_provider_types_roundtrip() {
    let req = ProviderRequest {
        model: "claude-sonnet-4".to_string(),
        messages: vec![ProviderMessage {
            role: "user".to_string(),
            content: vec![ProviderContent::Text("Hello".to_string())],
        }],
        tools: vec![],
        system_prompt: "You are a helpful assistant".to_string(),
        max_tokens: 4096,
        temperature: Some(0.7),
        tool_choice: ToolChoice::Auto,
        cache_control: vec![],
        credential: Credential::ApiKey("sk-xxx".to_string()),
        thinking: ThinkingParams::Disabled,
    };
    json_only_roundtrip(&req);
}