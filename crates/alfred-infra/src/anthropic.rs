//! AnthropicProvider — Anthropic Messages API + SSE streaming

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use futures::stream::Stream;
use futures::StreamExt;
use bytes::Bytes;
use tracing::debug;

use alfred_core::provider::{Provider, ProviderCtx, ProviderStream};
use alfred_proto::{
    Credential, ModelCaps, ModelDesc, ModelTier, Pricing, ProviderCaps, ProviderError,
    ProviderRequest, StreamChunk, StopReason, ThinkingFormat, ThinkingLevel,
    ThinkingLevelMap, ThinkingSpec,
};

/// Anthropic LLM Provider
pub struct AnthropicProvider {
    client: reqwest::Client,
    base_url: String,
    api_version: String,
    /// 认证模式：API key 或 OAuth Bearer token
    auth_mode: AuthMode,
    /// 可选 profile ID（用于 Metask OAuth 网关）
    profile_id: Option<String>,
}

/// 认证模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    /// Anthropic 原生：x-api-key header
    ApiKey,
    /// OAuth / 兼容端点：Authorization: Bearer header
    BearerToken,
}

impl AnthropicProvider {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(300))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            base_url: "https://api.anthropic.com".to_string(),
            api_version: "2023-06-01".to_string(),
            auth_mode: AuthMode::ApiKey,
            profile_id: None,
        }
    }

    /// 从环境变量 ANTHROPIC_API_KEY 构造（生产用）
    pub fn from_env() -> Option<Self> {
        std::env::var("ANTHROPIC_API_KEY")
            .ok()
            .map(|_| Self::new())
    }

    pub fn with_base_url(base_url: &str) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(300))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            base_url: base_url.to_string(),
            api_version: "2023-06-01".to_string(),
            auth_mode: AuthMode::ApiKey,
            profile_id: None,
        }
    }

    /// 用 Bearer token 认证模式构造（用于 OAuth / 兼容端点如 Metask）
    pub fn with_bearer_auth(base_url: &str) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(300))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            base_url: base_url.to_string(),
            api_version: "2023-06-01".to_string(),
            auth_mode: AuthMode::BearerToken,
            profile_id: None,
        }
    }

    /// 设置 profile ID（用于 Metask OAuth 网关的 X-Metacode-Profile-Id header）
    pub fn with_profile_id(mut self, profile_id: &str) -> Self {
        self.profile_id = Some(profile_id.to_string());
        self
    }

    fn extract_api_key(&self, req: &ProviderRequest) -> Result<String, ProviderError> {
        match &req.credential {
            Credential::ApiKey(key) => Ok(key.clone()),
            Credential::OAuth { token, .. } => Ok(token.clone()),
            Credential::None => Err(ProviderError::AuthenticationFailed),
        }
    }

    fn build_request_body(&self, req: &ProviderRequest) -> serde_json::Value {
        let mut body = serde_json::json!({
            "model": req.model,
            "max_tokens": req.max_tokens,
            "stream": true,
            "messages": req.messages.iter().map(|m| {
                serde_json::json!({
                    "role": m.role,
                    "content": m.content.iter().map(|c| match c {
                        alfred_proto::ProviderContent::Text(t) => {
                            serde_json::json!({"type": "text", "text": t})
                        }
                        alfred_proto::ProviderContent::ToolUse { id, name, input } => {
                            serde_json::json!({"type": "tool_use", "id": id, "name": name, "input": input})
                        }
                        alfred_proto::ProviderContent::ToolResult { tool_use_id, content, is_error } => {
                            serde_json::json!({"type": "tool_result", "tool_use_id": tool_use_id, "content": content, "is_error": is_error})
                        }
                        _ => serde_json::Value::Null,
                    }).collect::<Vec<_>>()
                })
            }).collect::<Vec<_>>(),
        });

        if !req.system_prompt.is_empty() {
            body["system"] = serde_json::json!([{"type": "text", "text": req.system_prompt.clone()}]);
        }

        if let Some(temp) = req.temperature {
            body["temperature"] = serde_json::json!(temp);
        }

        if !req.tools.is_empty() {
            body["tools"] = serde_json::Value::Array(
                req.tools.iter().map(|t| {
                    serde_json::json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.input_schema,
                    })
                }).collect(),
            );
        }

        // thinking params
        match &req.thinking {
            alfred_proto::ThinkingParams::Anthropic { effort } => {
                body["thinking"] = serde_json::json!({"type": "enabled", "budget_tokens": match effort.as_str() {
                    "low" => 5000,
                    "medium" => 10000,
                    "high" => 32000,
                    _ => 10000,
                }});
            }
            alfred_proto::ThinkingParams::Disabled => {}
            _ => {}
        }

        body
    }

    fn map_error(status: u16, body: &str) -> ProviderError {
        match status {
            401 | 403 => ProviderError::AuthenticationFailed,
            429 => ProviderError::RateLimit { retry_after_ms: None },
            400 | 422 => ProviderError::InvalidRequest(body.to_string()),
            500..=599 => ProviderError::ServerError {
                status,
                message: body.to_string(),
            },
            _ => ProviderError::ServerError {
                status,
                message: body.to_string(),
            },
        }
    }

    fn default_models() -> Vec<ModelDesc> {
        vec![
            ModelDesc {
                id: "claude-sonnet-4-20250514".to_string(),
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
                    level_map: ThinkingLevelMap {
                        off: Some("off".to_string()),
                        low: Some("low".to_string()),
                        medium: Some("medium".to_string()),
                        high: Some("high".to_string()),
                        ..Default::default()
                    },
                    default_level: ThinkingLevel::Medium,
                },
                aliases: vec!["sonnet".to_string(), "claude-sonnet".to_string()],
            },
            ModelDesc {
                id: "claude-opus-4-20250514".to_string(),
                provider: "anthropic".to_string(),
                display_name: "Claude Opus 4".to_string(),
                tier: ModelTier::Flagship,
                context_window: 200000,
                max_output_tokens: 16384,
                pricing: Pricing {
                    input_per_mtok: 15.0,
                    output_per_mtok: 75.0,
                    cache_write_per_mtok: 18.75,
                    cache_read_per_mtok: 1.5,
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
                    level_map: ThinkingLevelMap {
                        off: Some("off".to_string()),
                        low: Some("low".to_string()),
                        medium: Some("medium".to_string()),
                        high: Some("high".to_string()),
                        ..Default::default()
                    },
                    default_level: ThinkingLevel::High,
                },
                aliases: vec!["opus".to_string(), "claude-opus".to_string()],
            },
            ModelDesc {
                id: "claude-haiku-3-5-20241022".to_string(),
                provider: "anthropic".to_string(),
                display_name: "Claude Haiku 3.5".to_string(),
                tier: ModelTier::Fast,
                context_window: 200000,
                max_output_tokens: 8192,
                pricing: Pricing {
                    input_per_mtok: 0.8,
                    output_per_mtok: 4.0,
                    cache_write_per_mtok: 1.0,
                    cache_read_per_mtok: 0.08,
                },
                caps: ModelCaps {
                    supports_vision: true,
                    supports_tool_use: true,
                    supports_cache_control: true,
                    supports_parallel_tool_use: true,
                    supports_thinking: false,
                    supports_json_mode: false,
                },
                thinking: ThinkingSpec {
                    format: ThinkingFormat::None,
                    level_map: ThinkingLevelMap::default(),
                    default_level: ThinkingLevel::Off,
                },
                aliases: vec!["haiku".to_string(), "claude-haiku".to_string()],
            },
        ]
    }
}

impl Default for AnthropicProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    async fn stream(
        &self,
        req: &ProviderRequest,
        ctx: &ProviderCtx,
    ) -> Result<ProviderStream, ProviderError> {
        let api_key = self.extract_api_key(req)?;
        let body = self.build_request_body(req);
        let url = format!("{}/v1/messages", self.base_url);

        let request_builder = self
            .client
            .post(&url)
            .header("anthropic-version", &self.api_version)
            .header("content-type", "application/json")
            .header("accept", "text/event-stream");

        // 添加 profile ID header（用于 Metask OAuth 网关）
        let request_builder = if let Some(ref pid) = self.profile_id {
            request_builder.header("X-Metacode-Profile-Id", pid)
        } else {
            request_builder
        };

        // 根据认证模式选择 header
        let response = match self.auth_mode {
            AuthMode::ApiKey => {
                request_builder
                    .header("x-api-key", &api_key)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| ProviderError::NetworkFailure(e.to_string()))?
            }
            AuthMode::BearerToken => {
                request_builder
                    .header("Authorization", format!("Bearer {}", api_key))
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| ProviderError::NetworkFailure(e.to_string()))?
            }
        };

        let status = response.status().as_u16();
        if status != 200 {
            let body = response.text().await.unwrap_or_default();
            return Err(Self::map_error(status, &body));
        }

        // SSE stream parsing
        let byte_stream = Box::pin(response.bytes_stream());
        let cancel = ctx.cancel.clone();
        let usage_sink = ctx.usage_sink.clone();

        let sse_stream = SseStream::new(byte_stream, cancel, usage_sink);

        Ok(Box::pin(sse_stream))
    }

    fn capabilities(&self) -> ProviderCaps {
        ProviderCaps {
            supports_thinking: true,
            supports_vision: true,
            supports_cache_control: true,
            supports_tool_choice: true,
            max_context_tokens: 200000,
            max_output_tokens: 16384,
        }
    }

    fn models(&self) -> &[ModelDesc] {
        // 返回静态 slice（用 OnceLock 缓存）
        static MODELS: std::sync::OnceLock<Vec<ModelDesc>> = std::sync::OnceLock::new();
        MODELS.get_or_init(Self::default_models)
    }
}

/// SSE 流解析器
struct SseStream {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    buffer: String,
    cancel: tokio_util::sync::CancellationToken,
    usage_sink: Arc<dyn alfred_core::UsageSink>,
    // 解析出的 chunks 队列（避免丢弃）
    pending_chunks: VecDeque<StreamChunk>,
    // tool_use 累积
    current_tool_id: Option<String>,
    current_tool_name: Option<String>,
    current_tool_json: String,
}

impl SseStream {
    fn new(
        inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
        cancel: tokio_util::sync::CancellationToken,
        usage_sink: Arc<dyn alfred_core::UsageSink>,
    ) -> Self {
        Self {
            inner,
            buffer: String::new(),
            cancel,
            usage_sink,
            pending_chunks: VecDeque::new(),
            current_tool_id: None,
            current_tool_name: None,
            current_tool_json: String::new(),
        }
    }

    /// 解析 SSE buffer 中的完整事件
    fn parse_events(&mut self) -> Vec<StreamChunk> {
        let mut chunks = Vec::new();

        loop {
            // 找到下一个完整的 SSE event（空行分隔）
            let event_end = match self.buffer.find("\n\n") {
                Some(pos) => pos,
                None => break,
            };

            let event_data = self.buffer[..event_end].to_string();
            self.buffer = self.buffer[event_end + 2..].to_string();

            // 解析 event 中的 data: 行
            for line in event_data.lines() {
                if let Some(data) = line.strip_prefix("data: ") {
                    if data == "[DONE]" {
                        continue;
                    }

                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(data) {
                        if let Some(chunk) = self.parse_sse_event(&json) {
                            chunks.push(chunk);
                        }
                    }
                }
            }
        }

        chunks
    }

    fn parse_sse_event(&mut self, json: &serde_json::Value) -> Option<StreamChunk> {
        let event_type = json.get("type").and_then(|v| v.as_str()).unwrap_or("");

        match event_type {
            "message_start" => {
                // 提取 usage
                if let Some(usage) = json.pointer("/message/usage") {
                    let u = self.parse_usage(usage);
                    self.usage_sink.report(u.clone());
                    return Some(StreamChunk::UsageUpdate(u));
                }
                None
            }
            "content_block_delta" => {
                let delta_type = json
                    .pointer("/delta/type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                match delta_type {
                    "text_delta" => {
                        let text = json
                            .pointer("/delta/text")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        return Some(StreamChunk::TextDelta(text.to_string()));
                    }
                    "input_json_delta" => {
                        // tool_use input 累积
                        let partial = json
                            .pointer("/delta/partial_json")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        self.current_tool_json.push_str(partial);
                        return Some(StreamChunk::ToolUseDelta {
                            id: self.current_tool_id.clone().unwrap_or_default(),
                            name: self.current_tool_name.clone().unwrap_or_default(),
                            partial_json: partial.to_string(),
                        });
                    }
                    _ => None,
                }
            }
            "content_block_start" => {
                let block_type = json
                    .pointer("/content_block/type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                if block_type == "tool_use" {
                    self.current_tool_id = json
                        .pointer("/content_block/id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    self.current_tool_name = json
                        .pointer("/content_block/name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    self.current_tool_json.clear();
                }
                None
            }
            "content_block_stop" => {
                // 如果有 pending tool_use，发出 complete
                if let (Some(id), Some(name)) =
                    (self.current_tool_id.take(), self.current_tool_name.take())
                {
                    let input: serde_json::Value = serde_json::from_str(&self.current_tool_json)
                        .unwrap_or(serde_json::Value::Object(serde_json::Map::new()));
                    self.current_tool_json.clear();
                    return Some(StreamChunk::ToolUseComplete {
                        id,
                        name,
                        input,
                    });
                }
                None
            }
            "message_delta" => {
                if let Some(usage) = json.pointer("/usage") {
                    let u = self.parse_usage(usage);
                    self.usage_sink.report(u.clone());
                    return Some(StreamChunk::UsageUpdate(u));
                }

                // 检查 stop_reason
                let stop_reason = json
                    .pointer("/delta/stop_reason")
                    .and_then(|v| v.as_str());

                if let Some(reason) = stop_reason {
                    return Some(StreamChunk::Stop(match reason {
                        "end_turn" => StopReason::EndTurn,
                        "tool_use" => StopReason::ToolUse,
                        "max_tokens" => StopReason::MaxTokens,
                        "stop_sequence" => StopReason::Stopped,
                        _ => StopReason::EndTurn,
                    }));
                }
                None
            }
            "message_stop" => {
                // stop 已在 message_delta 中发送
                None
            }
            "error" => {
                let msg = json
                    .pointer("/error/message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown error");
                return Some(StreamChunk::Stop(StopReason::Error(msg.to_string())));
            }
            _ => {
                debug!("unhandled SSE event type: {event_type}");
                None
            }
        }
    }

    fn parse_usage(&self, usage: &serde_json::Value) -> alfred_proto::Usage {
        alfred_proto::Usage {
            input_tokens: usage
                .get("input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            output_tokens: usage
                .get("output_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            cache_read_tokens: usage
                .get("cache_read_input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            cache_write_tokens: usage
                .get("cache_creation_input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            cost_usd: 0.0, // 由 caller 根据 pricing 计算
        }
    }
}

impl Stream for SseStream {
    type Item = Result<StreamChunk, ProviderError>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        // 检查 cancel
        if self.cancel.is_cancelled() {
            return std::task::Poll::Ready(Some(Err(ProviderError::StreamError(
                "cancelled".to_string(),
            ))));
        }

        // 先从 pending_chunks 取
        if let Some(chunk) = self.pending_chunks.pop_front() {
            return std::task::Poll::Ready(Some(Ok(chunk)));
        }

        // 尝试从 buffer 解析新 chunks
        let chunks = self.parse_events();
        for chunk in chunks {
            self.pending_chunks.push_back(chunk);
        }
        if let Some(chunk) = self.pending_chunks.pop_front() {
            return std::task::Poll::Ready(Some(Ok(chunk)));
        }

        // 从底层 stream 读取更多数据
        match self.inner.poll_next_unpin(cx) {
            std::task::Poll::Ready(Some(Ok(chunk))) => {
                self.buffer.push_str(&String::from_utf8_lossy(&chunk));

                // 尝试解析新数据
                let chunks = self.parse_events();
                for chunk in chunks {
                    self.pending_chunks.push_back(chunk);
                }
                if let Some(chunk) = self.pending_chunks.pop_front() {
                    return std::task::Poll::Ready(Some(Ok(chunk)));
                }

                // 数据不完整，继续等待
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
            std::task::Poll::Ready(Some(Err(e))) => {
                std::task::Poll::Ready(Some(Err(ProviderError::StreamError(
                    e.to_string(),
                ))))
            }
            std::task::Poll::Ready(None) => {
                // stream 结束，尝试解析剩余 buffer
                if !self.buffer.is_empty() {
                    let chunks = self.parse_events();
                    for chunk in chunks {
                        self.pending_chunks.push_back(chunk);
                    }
                    if let Some(chunk) = self.pending_chunks.pop_front() {
                        return std::task::Poll::Ready(Some(Ok(chunk)));
                    }
                }
                std::task::Poll::Ready(None)
            }
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }
}