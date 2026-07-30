//! 元工具 — PlanGate / MemoryStore / Verify / WebSearch / WebFetch / AskUser
//!
//! 这些工具操作 agent 内部状态或调用基础设施服务。


use async_trait::async_trait;
use serde_json::json;

use alfred_core::tool::Tool;
use alfred_proto::{
    CacheScope, ContentBlock, PerceptionCategory, PermissionDecision, ToolDefinition,
    ToolError, ToolInput, ToolResult,
};

/// PlanGate 工具 — 进入/退出 plan mode
pub struct PlanGateTool {
    def: ToolDefinition,
}

impl PlanGateTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "PlanGate".to_string(),
                description: "Transitions into or out of plan mode.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "action": {"type": "string", "enum": ["enter", "exit"]},
                        "plan": {"type": "string", "description": "Plan content for approval"}
                    },
                    "required": ["action"]
                }),
            },
        }
    }
}

impl Default for PlanGateTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for PlanGateTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let action = input.input.get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing action".to_string()))?;

        match action {
            "enter" => {
                let plan = input.input.get("plan")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                // 设置 session 为 Plan 模式
                let prev_mode = caps.session.mode();
                caps.session.set_mode(alfred_proto::SessionMode::Plan {
                    prev_mode: Box::new(prev_mode),
                }).await;

                Ok(ToolResult {
                    tool_use_id: input.tool_use_id,
                    content: vec![alfred_proto::ContentBlock::Text(format!(
                        "Plan mode entered. Plan:\n{}", plan
                    ))],
                    is_error: false,
                    tool_updates: vec![],
                    metadata: None,
                })
            }
            "exit" => {
                let plan = input.input.get("plan")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                // 恢复 session 为之前的模式（从 Plan 模式退出时）
                let current_mode = caps.session.mode();
                let restored = match current_mode {
                    alfred_proto::SessionMode::Plan { prev_mode } => *prev_mode,
                    other => other,
                };
                caps.session.set_mode(restored).await;

                // 如果有 plan 文本，提交为 TaskDAG
                let summary = if !plan.is_empty() {
                    // 解析 plan 为 steps（简化：按行分割）
                    let steps: Vec<alfred_proto::PlanStep> = plan
                        .lines()
                        .filter(|l| !l.trim().is_empty())
                        .enumerate()
                        .map(|(i, line)| alfred_proto::PlanStep {
                            text: line.trim().to_string(),
                            deps: if i > 0 { vec![i - 1] } else { vec![] },
                        })
                        .collect();

                    if !steps.is_empty() {
                        let proposed = alfred_proto::ProposedPlan {
                            title: "PlanGate plan".to_string(),
                            steps,
                            truncated: false,
                        };
                        match caps.memory.task_commit_dag(&proposed).await {
                            Ok(committed) => format!(
                                "Plan mode exited. Committed DAG with {} steps (dag_id: {}).",
                                committed.steps_committed,
                                committed.dag_id.as_str()
                            ),
                            Err(e) => format!("Plan mode exited, but DAG commit failed: {:?}", e),
                        }
                    } else {
                        "Plan mode exited.".to_string()
                    }
                } else {
                    "Plan mode exited.".to_string()
                };

                Ok(ToolResult {
                    tool_use_id: input.tool_use_id,
                    content: vec![alfred_proto::ContentBlock::Text(summary)],
                    is_error: false,
                    tool_updates: vec![],
                    metadata: None,
                })
            }
            _ => Err(ToolError::InvalidInput(format!("unknown action: {}", action))),
        }
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// MemoryStore 工具 — 存储记忆到 memory engine
pub struct MemoryStoreTool {
    def: ToolDefinition,
}

impl MemoryStoreTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "MemoryStore".to_string(),
                description: "Stores a memory entry in the memory engine.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "channel": {"type": "string", "enum": ["project", "auto", "knowledge_graph"]},
                        "key": {"type": "string"},
                        "value": {"type": "string"}
                    },
                    "required": ["channel", "key", "value"]
                }),
            },
        }
    }
}

impl Default for MemoryStoreTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for MemoryStoreTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let channel_str = input.input.get("channel")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing channel".to_string()))?;
        let key = input.input.get("key")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing key".to_string()))?
            .to_string();
        let value = input.input.get("value")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing value".to_string()))?
            .to_string();

        // 通过 store_auto 存储（channel 仅作为元数据记录）
        let entry = alfred_proto::MemoryEntry {
            id: alfred_proto::MemoryId::new(),
            kind: alfred_proto::MemoryKind::Note,
            content: format!("[{}/{}] {}", channel_str, key, value),
            source_session: alfred_proto::SessionId::nil(),
            confidence: 0.8,
            created_at: chrono::Utc::now(),
            level: alfred_proto::MemoryLevel::Session,
        };

        caps.memory.store_auto(entry).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!("memory stored: {}/{}", channel_str, key))],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Olfactory }
}

/// Verify 工具 — 触发验证引擎检查
pub struct VerifyTool {
    def: ToolDefinition,
}

impl VerifyTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Verify".to_string(),
                description: "Runs verification checks on a claim or artifact.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "claim": {"type": "string"},
                        "evidence": {"type": "array", "items": {"type": "string"}},
                        "checks": {"type": "array", "items": {"type": "string"}}
                    },
                    "required": ["claim"]
                }),
            },
        }
    }
}

impl Default for VerifyTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for VerifyTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let claim = input.input.get("claim")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing claim".to_string()))?
            .to_string();

        // 构建 AcceptanceSpec
        let spec = alfred_proto::AcceptanceSpec {
            criteria: vec![alfred_proto::Criterion {
                description: claim.clone(),
                check_name: "claim_verify".to_string(),
                required: true,
            }],
            judge: None,
            verification_agent: false,
        };

        let result = caps.verification.verify(&spec, caps).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        let text = match result {
            alfred_proto::VerificationResult::Pass { evidence } => {
                format!("verification PASSED ({} evidence)", evidence.len())
            }
            alfred_proto::VerificationResult::Fail { evidence, reason } => {
                format!("verification FAILED: {} ({} evidence)", reason, evidence.len())
            }
            alfred_proto::VerificationResult::Inconclusive => {
                "verification INCONCLUSIVE".to_string()
            }
        };

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(text)],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// WebSearch 工具 — 通过 NetClient 发起网络搜索
pub struct WebSearchTool {
    def: ToolDefinition,
}

impl WebSearchTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "WebSearch".to_string(),
                description: "Searches the web for information.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"},
                        "max_results": {"type": "integer"}
                    },
                    "required": ["query"]
                }),
            },
        }
    }
}

impl Default for WebSearchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for WebSearchTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let query = input.input.get("query")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing query".to_string()))?;

        // 使用沙箱验证网络请求
        if let Err(e) = caps.sandbox.validate_network("websearch").await {
            return Err(ToolError::PermissionDenied(format!("network blocked: {:?}", e)));
        }

        // 构造搜索 URL（使用 reqwest 直接请求搜索 API）
        // 当前实现为简化版：直接 HTTP GET 搜索引擎
        let search_url = format!("https://api.duckduckgo.com/?q={}&format=json&no_html=1&skip_disambig=1",
            urlencoding::encode(query));

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| ToolError::ExecutionFailed(format!("http client: {e}")))?;

        let resp = client.get(&search_url).send().await
            .map_err(|e| ToolError::ExecutionFailed(format!("web search request: {e}")))?;

        let body = resp.text().await
            .map_err(|e| ToolError::ExecutionFailed(format!("read response: {e}")))?;

        // 提取摘要文本（DuckDuckGo Instant Answer API 返回 JSON）
        let summary = if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
            let abstract_text = json.get("AbstractText").and_then(|v| v.as_str()).unwrap_or("");
            let abstract_source = json.get("AbstractSource").and_then(|v| v.as_str()).unwrap_or("");
            let heading = json.get("Heading").and_then(|v| v.as_str()).unwrap_or(query);
            if abstract_text.is_empty() {
                format!("WebSearch: {} — no instant answer found", heading)
            } else {
                format!("WebSearch: {}\n{}\nSource: {}", heading, abstract_text, abstract_source)
            }
        } else {
            format!("WebSearch: {} — response parse failed", query)
        };

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![alfred_proto::ContentBlock::Text(summary)],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Ear }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
}

/// WebFetch 工具 — 通过 NetClient 抓取 URL 内容
pub struct WebFetchTool {
    def: ToolDefinition,
}

impl WebFetchTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "WebFetch".to_string(),
                description: "Fetches content from a URL.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "url": {"type": "string"},
                        "prompt": {"type": "string", "description": "What to extract from the content"}
                    },
                    "required": ["url"]
                }),
            },
        }
    }
}

impl Default for WebFetchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for WebFetchTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let url = input.input.get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing url".to_string()))?
            .to_string();
        let prompt = input.input.get("prompt")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        // 沙箱验证 URL 的域名
        if let Some(host) = url.split("//").nth(1).and_then(|h| h.split('/').next()) {
            if let Err(e) = caps.sandbox.validate_network(host).await {
                return Err(ToolError::PermissionDenied(format!("network blocked: {:?}", e)));
            }
        }

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .map_err(|e| ToolError::ExecutionFailed(format!("http client: {e}")))?;

        let resp = client.get(&url).send().await
            .map_err(|e| ToolError::ExecutionFailed(format!("fetch {url}: {e}")))?;

        let content_type = resp.headers().get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("text/html")
            .to_string();

        let body = resp.text().await
            .map_err(|e| ToolError::ExecutionFailed(format!("read body: {e}")))?;

        // 提取纯文本（移除 HTML 标签）
        let text = if content_type.contains("html") {
            strip_html_tags(&body)
        } else {
            body
        };

        // 截取前 5000 字符
        let truncated = if text.chars().count() > 5000 {
            format!("{}\n\n... [truncated, {} total chars]", text.chars().take(5000).collect::<String>(), text.chars().count())
        } else {
            text
        };

        let result = if prompt.is_empty() {
            truncated
        } else {
            format!("Prompt: {}\n\nContent from {}:\n{}", prompt, url, truncated)
        };

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![alfred_proto::ContentBlock::Text(result)],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Ear }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
}

/// AskUser 工具 — 通过 UI sink 向用户提问
pub struct AskUserTool {
    def: ToolDefinition,
}

impl AskUserTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "AskUser".to_string(),
                description: "Asks the user a clarifying question.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "question": {"type": "string"},
                        "options": {"type": "array", "items": {"type": "string"}}
                    },
                    "required": ["question"]
                }),
            },
        }
    }
}

impl Default for AskUserTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for AskUserTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let question = input.input.get("question")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing question".to_string()))?;
        let options: Vec<String> = input.input.get("options")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();

        // 通过 UiSink::interact(QuestionAsk) 向用户提问
        let ui_options: Vec<alfred_proto::QuestionOption> = if options.is_empty() {
            vec![alfred_proto::QuestionOption {
                label: "(free text)".to_string(),
                description: "Type your own response".to_string(),
                value: "free_text".to_string(),
            }]
        } else {
            options.iter().map(|o| alfred_proto::QuestionOption {
                label: o.clone(),
                description: String::new(),
                value: o.clone(),
            }).collect()
        };

        let ui_req = alfred_proto::UiRequest::UserQuestion(
            alfred_proto::UserQuestionRequest {
                questions: vec![alfred_proto::Question {
                    header: "AskUser".to_string(),
                    question: question.to_string(),
                    options: ui_options,
                    multi_select: false,
                    allow_other: options.is_empty(),
                    required: true,
                }],
            }
        );

        match caps.ui_sink.interact(&ui_req).await {
            alfred_proto::UiResponse::Question(resp) => {
                // 从 answers HashMap 中提取第一个答案
                let answer = resp.answers.values().next().map(|a| match a {
                    alfred_proto::QuestionAnswer::Selected(ids) => ids.join(", "),
                    alfred_proto::QuestionAnswer::Other(text) => text.clone(),
                    alfred_proto::QuestionAnswer::Skipped => "(skipped)".to_string(),
                }).unwrap_or_else(|| "(no answer)".to_string());

                Ok(ToolResult {
                    tool_use_id: input.tool_use_id,
                    content: vec![alfred_proto::ContentBlock::Text(answer)],
                    is_error: false,
                    tool_updates: vec![],
                    metadata: None,
                })
            }
            alfred_proto::UiResponse::Cancelled { reason } => {
                Err(ToolError::ExecutionFailed(format!(
                    "question cancelled: {:?}", reason
                )))
            }
            _ => Err(ToolError::ExecutionFailed(
                "AskUser: unexpected UI response type".to_string()
            )),
        }
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { true }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// HTML 标签移除
fn strip_html_tags(html: &str) -> String {
    let mut result = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => { in_tag = true; }
            '>' => { in_tag = false; }
            _ if !in_tag => { result.push(ch); }
            _ => {}
        }
    }
    while result.contains("\n\n\n") {
        result = result.replace("\n\n\n", "\n\n");
    }
    result.trim().to_string()
}

/// URL 编码（避免额外依赖）
mod urlencoding {
    pub fn encode(s: &str) -> String {
        s.bytes().map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            b' ' => "+".to_string(),
            _ => format!("%{:02X}", b),
        }).collect()
    }
}