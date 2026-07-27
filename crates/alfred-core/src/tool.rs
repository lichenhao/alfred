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
    /// 仅定义（无实例）的工具——通过 proto ToolUpdate::Add 注册
    /// 这些工具会出现在 list() 中但无法执行（get() 返回 None）
    defs_only: RwLock<HashMap<String, ToolDefinition>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: RwLock::new(HashMap::new()),
            defs_only: RwLock::new(HashMap::new()),
        }
    }

    pub fn register(&self, name: &str, tool: Arc<dyn Tool>) {
        self.tools.write().insert(name.to_string(), tool);
        // 注册实例后清除 defs_only 中的占位
        self.defs_only.write().remove(name);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.read().get(name).cloned()
    }

    pub fn list(&self) -> Vec<ToolDefinition> {
        let tools = self.tools.read();
        let defs_only = self.defs_only.read();
        let mut result: Vec<ToolDefinition> = tools.values().map(|t| t.def().clone()).collect();
        result.extend(defs_only.values().cloned());
        result
    }

    /// 在 inter-turn gap 统一应用 pending tool_updates（无并发竞态）
    /// 注意：proto 版 ToolUpdate::Add 不含 tool 实例，仅注册 def。
    /// 完整 tool 注册需要通过 register() 方法。
    pub fn apply_updates(&self, updates: Vec<alfred_proto::ToolUpdate>) {
        let mut tools = self.tools.write();
        let mut defs_only = self.defs_only.write();
        for update in updates {
            match update {
                alfred_proto::ToolUpdate::Add { name, def, .. } => {
                    // proto 版无 tool 实例——存储 def 使其出现在 list() 中
                    // 实际 tool 实例注册需通过 register() 方法
                    if !tools.contains_key(&name) {
                        defs_only.insert(name.clone(), def.clone());
                        tracing::info!(
                            name = %name,
                            "ToolUpdate::Add registered def-only (no tool instance); use register() for execution"
                        );
                    }
                }
                alfred_proto::ToolUpdate::Remove(name) => {
                    tools.remove(&name);
                    defs_only.remove(&name);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_def(name: &str) -> ToolDefinition {
        ToolDefinition {
            name: name.to_string(),
            description: "test".to_string(),
            input_schema: serde_json::json!({}),
        }
    }

    #[test]
    fn test_apply_updates_add_def_only() {
        let reg = ToolRegistry::new();
        let def = make_def("dynamic_tool");
        let updates = vec![alfred_proto::ToolUpdate::Add {
            name: "dynamic_tool".to_string(),
            def: def.clone(),
        }];
        reg.apply_updates(updates);

        // def 应出现在 list() 中
        let list = reg.list();
        assert!(list.iter().any(|d| d.name == "dynamic_tool"), "def-only tool missing from list");

        // get() 返回 None（无实例）
        assert!(reg.get("dynamic_tool").is_none(), "def-only tool should not have instance");
    }

    #[test]
    fn test_apply_updates_remove() {
        let reg = ToolRegistry::new();
        let def = make_def("temp_tool");
        reg.apply_updates(vec![alfred_proto::ToolUpdate::Add {
            name: "temp_tool".to_string(),
            def: def.clone(),
        }]);
        assert!(reg.list().iter().any(|d| d.name == "temp_tool"));

        reg.apply_updates(vec![alfred_proto::ToolUpdate::Remove("temp_tool".to_string())]);
        assert!(!reg.list().iter().any(|d| d.name == "temp_tool"));
    }
}