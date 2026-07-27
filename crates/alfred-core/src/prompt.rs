//! PromptRegistry + PromptSection trait + PromptConfig + PromptCtx
//!
//! system prompt 的唯一权威来源是 PromptRegistry。

pub mod sections;

use std::collections::{HashMap, HashSet};

use parking_lot::RwLock;

use alfred_proto::CacheScope;

use crate::capability::Capabilities;
use crate::session::Session;

/// Prompt 组装参数（不是完整 system prompt）
#[derive(Debug, Clone, Default)]
pub struct PromptConfig {
    pub section_overrides: HashMap<String, String>,
    pub disabled_sections: HashSet<String>,
    pub output_style: Option<String>,
    pub plan_mode: bool,
}

/// Prompt 注册表
pub struct PromptRegistry {
    sections: RwLock<Vec<Box<dyn PromptSection>>>,
    session_cache: RwLock<HashMap<String, String>>,
}

impl PromptRegistry {
    pub fn new() -> Self {
        Self {
            sections: RwLock::new(Vec::new()),
            session_cache: RwLock::new(HashMap::new()),
        }
    }

    pub fn register(&self, section: Box<dyn PromptSection>) {
        self.sections.write().push(section);
    }

    /// 获取所有已注册 section 的名称（用于测试/诊断）
    pub fn section_names(&self) -> Vec<String> {
        self.sections.read().iter().map(|s| s.name().to_string()).collect()
    }

    /// 渲染完整 system prompt
    pub fn render(&self, ctx: &PromptCtx, config: &PromptConfig) -> String {
        let mut parts = Vec::new();
        let sections = self.sections.read();

        for section in sections.iter() {
            let name = section.name();

            // 跳过禁用的 section
            if config.disabled_sections.contains(name) {
                continue;
            }

            // 检查 override（空字符串 override 跳过——避免空 boundary）
            if let Some(override_content) = config.section_overrides.get(name) {
                if override_content.is_empty() {
                    continue;
                }
                parts.push(format!(
                    "---boundary:{name}:{cache_scope}---\n{override_content}",
                    cache_scope = match section.cache_scope() {
                        CacheScope::Global => "Global",
                        CacheScope::Session => "Session",
                        CacheScope::None => "None",
                    }
                ));
                continue;
            }

            // 检查缓存
            if !section.is_dynamic() {
                let cache_key = name.to_string();
                if let Some(cached) = self.session_cache.read().get(&cache_key) {
                    parts.push(cached.clone());
                    continue;
                }
            }

            // 渲染
            let rendered = section.render(ctx);

            // 跳过空内容的 dynamic section（如 memory_context 无记忆时）
            if section.is_dynamic() && rendered.is_empty() {
                continue;
            }

            let boundary = format!(
                "---boundary:{name}:{cache_scope}---\n{rendered}",
                cache_scope = match section.cache_scope() {
                    CacheScope::Global => "Global",
                    CacheScope::Session => "Session",
                    CacheScope::None => "None",
                }
            );

            // 缓存非动态 section
            if !section.is_dynamic() && section.cache_scope() != CacheScope::None {
                self.session_cache
                    .write()
                    .insert(name.to_string(), boundary.clone());
            }

            parts.push(boundary);
        }

        parts.join("\n\n")
    }

    /// 清除 session scope 缓存（/clear 或 /compact 时调用）
    pub fn clear_session_cache(&self) {
        self.session_cache.write().clear();
    }
}

impl Default for PromptRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Prompt Section trait
pub trait PromptSection: Send + Sync {
    fn name(&self) -> &str;
    fn cache_scope(&self) -> CacheScope;
    fn render(&self, ctx: &PromptCtx) -> String;
    fn is_dynamic(&self) -> bool;
}

/// Prompt 渲染上下文
pub struct PromptCtx<'a> {
    pub session: &'a Session,
    pub caps: &'a Capabilities,
    pub opts: &'a crate::agent_loop::LoopOptions,
}