//! Tool trait + ToolRegistry
//!
//! Tool trait 定义工具接口。ToolUpdate::Add 的完整版含 `Arc<dyn Tool>` 字段，
//! 在此模块定义（core 层，非 proto）。

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;

use alfred_proto::{
    CacheScope, PerceptionCategory, ToolDefinition, ToolError, ToolInput, ToolMetadata,
    ToolResult,
};

use crate::capability::Capabilities;
use alfred_proto::PermissionDecision;

/// Tool trait — 工具接口
#[async_trait]
pub trait Tool: Send + Sync {
    fn def(&self) -> &ToolDefinition;

    async fn call(&self, input: ToolInput, caps: &Capabilities) -> Result<ToolResult, ToolError>;

    async fn check_permission(
        &self,
        input: &ToolInput,
        caps: &Capabilities,
    ) -> PermissionDecision;

    fn is_read_only(&self) -> bool {
        false
    }

    fn is_concurrency_safe(&self) -> bool {
        false
    }

    fn perception_category(&self) -> PerceptionCategory {
        PerceptionCategory::Other
    }

    fn cache_scope(&self) -> CacheScope {
        CacheScope::Session
    }
}

/// 工具动态注册/注销（完整版，含 trait 对象）
#[derive(Clone)]
pub enum ToolUpdate {
    Add {
        name: String,
        def: ToolDefinition,
        tool: Arc<dyn Tool>,
    },
    Remove(String),
}

/// 工具注册表
pub struct ToolRegistry {
    tools: RwLock<HashMap<String, Arc<dyn Tool>>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: RwLock::new(HashMap::new()),
        }
    }

    pub fn register(&self, name: &str, tool: Arc<dyn Tool>) {
        self.tools.write().insert(name.to_string(), tool);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.read().get(name).cloned()
    }

    pub fn list(&self) -> Vec<ToolDefinition> {
        self.tools
            .read()
            .values()
            .map(|t| t.def().clone())
            .collect()
    }

    /// 在 inter-turn gap 统一应用 pending tool_updates（无并发竞态）
    /// 注意：proto 版 ToolUpdate::Add 不含 tool 实例，仅注册 def。
    /// 完整 tool 注册需要通过 register() 方法。
    pub fn apply_updates(&self, updates: Vec<alfred_proto::ToolUpdate>) {
        let mut tools = self.tools.write();
        for update in updates {
            match update {
                alfred_proto::ToolUpdate::Add { name, .. } => {
                    // proto 版无 tool 实例——需要通过外部机制注册
                    // 这里仅记录名称，实际注册走 register()
                    tracing::warn!("ToolUpdate::Add for '{name}' received but no tool instance (proto version); use ToolRegistry::register() instead");
                }
                alfred_proto::ToolUpdate::Remove(name) => {
                    tools.remove(&name);
                }
            }
        }
    }

    /// 在 inter-turn gap 统一应用 core 版 tool_updates（含 tool 实例）
    pub fn apply_core_updates(&self, updates: Vec<crate::tool::ToolUpdate>) {
        let mut tools = self.tools.write();
        for update in updates {
            match update {
                crate::tool::ToolUpdate::Add { name, tool, .. } => {
                    tools.insert(name, tool);
                }
                crate::tool::ToolUpdate::Remove(name) => {
                    tools.remove(&name);
                }
            }
        }
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}