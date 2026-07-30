//! ModelCatalog + ModelRouter + ThinkingSpec 实现
//!
//! 模型能力选择与路由：按任务类型/复杂度路由 + thinking level 解析。

use std::sync::Arc;

use parking_lot::RwLock;

use alfred_proto::{
    Complexity, ComplexityAssessor, ModelDesc,
    ModelTier, RouterConfig, TaskCategory, ThinkingFormat,
    ThinkingLevel, ThinkingLevelMap, ThinkingParams, ThinkingSpec,
};

use crate::provider::Provider;

/// 模型注册表
pub struct ModelCatalog {
    models: RwLock<Vec<ModelDesc>>,
}

impl ModelCatalog {
    pub fn new() -> Self {
        Self {
            models: RwLock::new(Vec::new()),
        }
    }

    pub fn register(&self, desc: ModelDesc) {
        self.models.write().push(desc);
    }

    pub fn get(&self, id_or_alias: &str) -> Option<ModelDesc> {
        let models = self.models.read();
        models
            .iter()
            .find(|m| m.id == id_or_alias || m.aliases.iter().any(|a| a == id_or_alias))
            .cloned()
    }

    pub fn by_tier(&self, tier: ModelTier) -> Vec<ModelDesc> {
        self.models
            .read()
            .iter()
            .filter(|m| m.tier == tier)
            .cloned()
            .collect()
    }

    pub fn resolve_alias(&self, alias: &str) -> Option<String> {
        self.models
            .read()
            .iter()
            .find(|m| m.aliases.iter().any(|a| a == alias))
            .map(|m| m.id.clone())
    }

    pub fn all(&self) -> Vec<ModelDesc> {
        self.models.read().clone()
    }

    /// 从 provider /v1/models 端点动态探测并更新
    pub async fn refresh_from_provider(&self, provider: &dyn Provider) -> Result<(), String> {
        let provider_models = provider.models();
        let mut catalog = self.models.write();
        for pm in provider_models {
            // 合并：如果 catalog 中已有同 id，更新；否则插入
            if let Some(existing) = catalog.iter_mut().find(|m| m.id == pm.id) {
                *existing = pm.clone();
            } else {
                catalog.push(pm.clone());
            }
        }
        tracing::info!("refreshed catalog from provider: {} models", provider_models.len());
        Ok(())
    }
}

impl Default for ModelCatalog {
    fn default() -> Self {
        Self::new()
    }
}

/// 模型路由器
pub struct ModelRouter {
    catalog: Arc<ModelCatalog>,
    config: RouterConfig,
}

/// 解析后的模型决策
#[derive(Debug, Clone)]
pub struct ResolvedModel {
    pub model_id: String,
    pub thinking: ThinkingParams,
    pub max_tokens: u32,
    pub needs_switch_compact: bool,
}

impl ModelRouter {
    pub fn new(catalog: Arc<ModelCatalog>, config: RouterConfig) -> Self {
        Self { catalog, config }
    }

    pub fn catalog(&self) -> &ModelCatalog {
        &self.catalog
    }

    pub fn config(&self) -> &RouterConfig {
        &self.config
    }

    /// 解析 model + thinking_level → ResolvedModel
    pub fn resolve(
        &self,
        opts: &ResolveOpts,
        conv_tokens: u32,
    ) -> Result<ResolvedModel, String> {
        // 1. model 来源优先级
        let model_id = if let Some(m) = &opts.model {
            m.clone()
        } else if let Some(cat) = opts.task_category {
            if let Some(routed) = self.config.task_routing.get(&cat) {
                routed.clone()
            } else {
                self.config.default_model.clone()
            }
        } else if self.config.complexity_routing.enabled {
            let complexity = self.assess_complexity(opts);
            self.config
                .complexity_routing
                .rules
                .iter()
                .find(|r| r.complexity == complexity)
                .map(|r| r.model.clone())
                .unwrap_or_else(|| self.config.default_model.clone())
        } else {
            self.config.default_model.clone()
        };

        // 2. 解析别名
        let model_id = self
            .catalog
            .resolve_alias(&model_id)
            .unwrap_or(model_id);

        let desc = self
            .catalog
            .get(&model_id)
            .ok_or_else(|| format!("model not found in catalog: {model_id}"))?;

        // 3. thinking_level 解析
        let level = if let Some(tl) = &opts.thinking_level {
            tl.clone()
        } else if self.config.complexity_routing.enabled {
            let complexity = self.assess_complexity(opts);
            self.config
                .complexity_routing
                .rules
                .iter()
                .find(|r| r.complexity == complexity)
                .map(|r| r.thinking)
                .unwrap_or(desc.thinking.default_level)
        } else {
            desc.thinking.default_level
        };

        let clamped = clamp_thinking_level(&level, &desc.thinking.level_map);
        let thinking_params = resolve_thinking_params(clamped, &desc.thinking);

        // 4. model_switch_compact 检查
        let needs_switch_compact =
            conv_tokens > desc.context_window.saturating_sub(desc.max_output_tokens);

        Ok(ResolvedModel {
            model_id,
            thinking: thinking_params,
            max_tokens: desc.max_output_tokens,
            needs_switch_compact,
        })
    }

    fn assess_complexity(&self, opts: &ResolveOpts) -> Complexity {
        match &self.config.complexity_routing.assessor {
            ComplexityAssessor::Heuristic => {
                // 启发式：基于任务描述长度和关键词
                let desc = &opts.task_description;
                if desc.len() > 500 || desc.contains("architecture") || desc.contains("refactor")
                {
                    Complexity::Complex
                } else if desc.len() > 100 || desc.contains("implement") {
                    Complexity::Moderate
                } else {
                    Complexity::Simple
                }
            }
            ComplexityAssessor::LlmPrejudge { .. } => {
                // LLM 预判需要 async 重构（assess_complexity 当前为同步方法）。
                // 按 CLAUDE.md §1.2，不应用硬编码值冒充动态计算结果。
                // 使用 Heuristic 作为降级，并记录 warn 让降级可观测。
                tracing::warn!(
                    "LlmPrejudge assessor configured but not yet implemented; \
                     falling back to Heuristic complexity assessment"
                );
                // 降级到 Heuristic 评估（复用上面的逻辑），而非返回固定值
                let desc = &opts.task_description;
                if desc.len() > 500 || desc.contains("architecture") || desc.contains("refactor")
                {
                    Complexity::Complex
                } else if desc.len() > 100 || desc.contains("implement") {
                    Complexity::Moderate
                } else {
                    Complexity::Simple
                }
            }
        }
    }
}

/// 路由解析选项
#[derive(Debug, Clone, Default)]
pub struct ResolveOpts {
    pub model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub task_category: Option<TaskCategory>,
    pub task_description: String,
}

/// 钳制抽象 level 到 model 支持的最近级别
fn clamp_thinking_level(
    requested: &ThinkingLevel,
    level_map: &ThinkingLevelMap,
) -> ThinkingLevel {
    let levels = [
        (ThinkingLevel::Off, &level_map.off),
        (ThinkingLevel::Minimal, &level_map.minimal),
        (ThinkingLevel::Low, &level_map.low),
        (ThinkingLevel::Medium, &level_map.medium),
        (ThinkingLevel::High, &level_map.high),
        (ThinkingLevel::XHigh, &level_map.xhigh),
        (ThinkingLevel::Max, &level_map.max),
    ];

    let requested_idx = levels
        .iter()
        .position(|(l, _)| l == requested)
        .unwrap_or(3); // default Medium

    // 向下找最近的 supported level
    for i in (0..=requested_idx).rev() {
        if levels[i].1.is_some() {
            return levels[i].0;
        }
    }
    // 向上找
    for i in requested_idx..levels.len() {
        if levels[i].1.is_some() {
            return levels[i].0;
        }
    }
    ThinkingLevel::Off
}

/// 从抽象 level + ThinkingSpec 生成 provider-specific 参数
fn resolve_thinking_params(
    level: ThinkingLevel,
    spec: &ThinkingSpec,
) -> ThinkingParams {
    if level == ThinkingLevel::Off {
        return ThinkingParams::Disabled;
    }

    let provider_value = match level {
        ThinkingLevel::Off => spec.level_map.off.clone(),
        ThinkingLevel::Minimal => spec.level_map.minimal.clone(),
        ThinkingLevel::Low => spec.level_map.low.clone(),
        ThinkingLevel::Medium => spec.level_map.medium.clone(),
        ThinkingLevel::High => spec.level_map.high.clone(),
        ThinkingLevel::XHigh => spec.level_map.xhigh.clone(),
        ThinkingLevel::Max => spec.level_map.max.clone(),
    }
    .unwrap_or_else(|| "medium".to_string());

    match &spec.format {
        ThinkingFormat::None => ThinkingParams::Disabled,
        ThinkingFormat::AnthropicReasoningEffort => {
            ThinkingParams::Anthropic { effort: provider_value }
        }
        ThinkingFormat::OpenAiReasoning => {
            ThinkingParams::OpenAi { effort: provider_value, summary: None }
        }
        ThinkingFormat::DeepSeekBudget => {
            let budget = match level {
                ThinkingLevel::Minimal => 1024,
                ThinkingLevel::Low => 4096,
                ThinkingLevel::Medium => 8192,
                ThinkingLevel::High => 16384,
                ThinkingLevel::XHigh => 24576,
                ThinkingLevel::Max => 32768,
                ThinkingLevel::Off => 0,
            };
            ThinkingParams::DeepSeek { budget }
        }
        ThinkingFormat::ChatTemplate(template) => {
            ThinkingParams::ChatTemplate {
                injection: template.replace("{level}", &provider_value),
            }
        }
    }
}