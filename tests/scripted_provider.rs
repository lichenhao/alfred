//! ScriptedProvider — 预录制 LLM 响应序列播放器
//!
//! 用于集成测试：模拟 LLM 的多轮响应（文本 + 工具调用），
//! 按顺序消费预录制脚本，验证 AgentLoop 全链路行为。
//!
//! 每个脚本条目对应一个 LLM turn 的完整响应（text + tool_uses + stop_reason）。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use parking_lot::RwLock;

use alfred_core::provider::{Provider, ProviderCtx, ProviderStream};
use alfred_proto::{
    ModelDesc, ProviderCaps, ProviderError, ProviderRequest, StreamChunk, StopReason,
};

/// 一个预录制的 LLM 响应 turn
#[derive(Debug, Clone)]
pub struct ScriptedTurn {
    /// 文本增量序列
    pub text_deltas: Vec<String>,
    /// 工具调用（在文本之后发送）
    pub tool_uses: Vec<ScriptedToolUse>,
    /// 停止原因
    pub stop_reason: StopReason,
}

/// 预录制工具调用
#[derive(Debug, Clone)]
pub struct ScriptedToolUse {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

impl ScriptedTurn {
    /// 纯文本响应，EndTurn
    pub fn text(text: &str) -> Self {
        Self {
            text_deltas: vec![text.to_string()],
            tool_uses: vec![],
            stop_reason: StopReason::EndTurn,
        }
    }

    /// 工具调用响应，ToolUse（需要继续 loop）
    pub fn tool_call(id: &str, name: &str, input: serde_json::Value) -> Self {
        Self {
            text_deltas: vec![],
            tool_uses: vec![ScriptedToolUse {
                id: id.to_string(),
                name: name.to_string(),
                input,
            }],
            stop_reason: StopReason::ToolUse,
        }
    }

    /// 文本 + 工具调用
    pub fn text_then_tool(text: &str, id: &str, name: &str, input: serde_json::Value) -> Self {
        Self {
            text_deltas: vec![text.to_string()],
            tool_uses: vec![ScriptedToolUse {
                id: id.to_string(),
                name: name.to_string(),
                input,
            }],
            stop_reason: StopReason::ToolUse,
        }
    }

    /// 多工具并行调用
    pub fn parallel_tools(calls: Vec<(&str, &str, serde_json::Value)>) -> Self {
        Self {
            text_deltas: vec![],
            tool_uses: calls
                .into_iter()
                .map(|(id, name, input)| ScriptedToolUse {
                    id: id.to_string(),
                    name: name.to_string(),
                    input,
                })
                .collect(),
            stop_reason: StopReason::ToolUse,
        }
    }
}

/// 脚本化 Provider — 按顺序播放预录制响应
pub struct ScriptedProvider {
    /// 预录制响应序列（按 turn 顺序）
    turns: RwLock<Vec<ScriptedTurn>>,
    /// 当前播放位置
    cursor: AtomicUsize,
    /// 收到的请求日志（用于验证）
    pub request_log: RwLock<Vec<LoggedRequest>>,
}

/// 已记录的 Provider 请求
#[derive(Debug, Clone)]
pub struct LoggedRequest {
    pub model: String,
    pub system_prompt: String,
    pub message_count: usize,
    pub tool_count: usize,
    pub timestamp: std::time::Instant,
}

impl ScriptedProvider {
    /// 创建脚本化 provider，注入预录制响应
    pub fn new(turns: Vec<ScriptedTurn>) -> Self {
        Self {
            turns: RwLock::new(turns),
            cursor: AtomicUsize::new(0),
            request_log: RwLock::new(vec![]),
        }
    }

    /// 当前播放位置
    pub fn cursor(&self) -> usize {
        self.cursor.load(Ordering::Relaxed)
    }

    /// 剩余未播放的 turn 数
    pub fn remaining(&self) -> usize {
        let total = self.turns.read().len();
        total.saturating_sub(self.cursor())
    }

    /// 追加更多 turn（动态扩展脚本）
    pub fn append_turn(&self, turn: ScriptedTurn) {
        self.turns.write().push(turn);
    }

    /// 获取请求日志
    pub fn requests(&self) -> Vec<LoggedRequest> {
        self.request_log.read().clone()
    }
}

#[async_trait]
impl Provider for ScriptedProvider {
    async fn stream(
        &self,
        req: &ProviderRequest,
        _ctx: &ProviderCtx,
    ) -> Result<ProviderStream, ProviderError> {
        // 记录请求
        {
            let mut log = self.request_log.write();
            log.push(LoggedRequest {
                model: req.model.clone(),
                system_prompt: req.system_prompt.clone(),
                message_count: req.messages.len(),
                tool_count: req.tools.len(),
                timestamp: std::time::Instant::now(),
            });
        }

        // 获取下一个 turn
        let idx = self.cursor.fetch_add(1, Ordering::Relaxed);
        let turns = self.turns.read();
        let turn = turns.get(idx).ok_or_else(|| {
            ProviderError::StreamError(
                format!("ScriptedProvider exhausted: cursor={} turns={}", idx, turns.len()),
            )
        })?;

        // 构建流
        let mut chunks: Vec<Result<StreamChunk, ProviderError>> = Vec::new();

        // 发送文本增量
        for delta in &turn.text_deltas {
            chunks.push(Ok(StreamChunk::TextDelta(delta.clone())));
        }

        // 发送工具调用
        for tu in &turn.tool_uses {
            chunks.push(Ok(StreamChunk::ToolUseComplete {
                id: tu.id.clone(),
                name: tu.name.clone(),
                input: tu.input.clone(),
            }));
        }

        // 发送停止
        chunks.push(Ok(StreamChunk::Stop(turn.stop_reason.clone())));

        let stream = futures::stream::iter(chunks);
        Ok(Box::pin(stream))
    }

    fn capabilities(&self) -> ProviderCaps {
        ProviderCaps {
            supports_thinking: false,
            supports_vision: false,
            supports_cache_control: false,
            supports_tool_choice: false,
            max_context_tokens: 200000,
            max_output_tokens: 16384,
        }
    }

    fn models(&self) -> &[ModelDesc] {
        &[]
    }
}