//! Model 相关纯数据类型 — ModelDesc, ThinkingSpec, RouterConfig 等

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// 模型能力描述
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelDesc {
    pub id: String,
    pub provider: String,
    pub display_name: String,
    pub tier: ModelTier,
    pub context_window: u32,
    pub max_output_tokens: u32,
    pub pricing: Pricing,
    pub caps: ModelCaps,
    pub thinking: ThinkingSpec,
    pub aliases: Vec<String>,
}

/// 模型能力分级
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ModelTier {
    Flagship,
    Standard,
    Fast,
    Reasoning,
}

/// 模型能力位
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelCaps {
    pub supports_vision: bool,
    pub supports_tool_use: bool,
    pub supports_cache_control: bool,
    pub supports_parallel_tool_use: bool,
    pub supports_thinking: bool,
    pub supports_json_mode: bool,
}

/// 定价
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pricing {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_write_per_mtok: f64,
    pub cache_read_per_mtok: f64,
}

/// 思考配置（per-model reasoning_effort）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThinkingSpec {
    pub format: ThinkingFormat,
    pub level_map: ThinkingLevelMap,
    pub default_level: ThinkingLevel,
}

/// 思考格式（provider-specific 映射）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ThinkingFormat {
    AnthropicReasoningEffort,
    OpenAiReasoning,
    DeepSeekBudget,
    ChatTemplate(String),
    None,
}

/// 抽象思考级别（统一接口，跨 provider）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ThinkingLevel {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

/// per-model 级别映射（null = 不支持该级别）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThinkingLevelMap {
    pub off: Option<String>,
    pub minimal: Option<String>,
    pub low: Option<String>,
    pub medium: Option<String>,
    pub high: Option<String>,
    pub xhigh: Option<String>,
    pub max: Option<String>,
}

impl Default for ThinkingLevelMap {
    fn default() -> Self {
        Self {
            off: Some("off".to_string()),
            minimal: None,
            low: Some("low".to_string()),
            medium: Some("medium".to_string()),
            high: Some("high".to_string()),
            xhigh: None,
            max: None,
        }
    }
}

/// 解析后的思考参数（由 ModelRouter 从抽象 ThinkingLevel + model ThinkingSpec 生成）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ThinkingParams {
    Disabled,
    Anthropic { effort: String },
    OpenAi { effort: String, summary: Option<String> },
    DeepSeek { budget: u32 },
    ChatTemplate { injection: String },
}

/// 路由器配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RouterConfig {
    pub default_model: String,
    pub fallback_model: Option<String>,
    pub task_routing: HashMap<TaskCategory, String>,
    pub complexity_routing: ComplexityRouting,
    pub subagent_model: SubagentModelPolicy,
}

/// 任务类别（按任务类型路由）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum TaskCategory {
    WebSearch,
    BackgroundJob,
    CodeEdit,
    Architecture,
    Verification,
    DeepReasoning,
}

/// 复杂度路由配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ComplexityRouting {
    pub enabled: bool,
    pub assessor: ComplexityAssessor,
    pub rules: Vec<ComplexityRule>,
}

/// 复杂度评估器
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ComplexityAssessor {
    Heuristic,
    LlmPrejudge { model: String },
}

/// 复杂度路由规则
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ComplexityRule {
    pub complexity: Complexity,
    pub model: String,
    pub thinking: ThinkingLevel,
}

/// 复杂度等级
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Complexity {
    Simple,
    Moderate,
    Complex,
}

/// 子代理模型策略
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum SubagentModelPolicy {
    Inherit,
    UseDefault,
    UseSpecified(String),
}