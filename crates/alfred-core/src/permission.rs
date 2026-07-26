//! PermissionEngine trait + PermissionRequest/Decision/Rule

use async_trait::async_trait;

use alfred_proto::{
    PermissionDecision, PermissionError, PermissionRequest, PermissionRule,
};

use crate::capability::Capabilities;

/// 权限引擎 trait
#[async_trait]
pub trait PermissionEngine: Send + Sync {
    async fn check(
        &self,
        req: &PermissionRequest,
        caps: &Capabilities,
    ) -> Result<PermissionDecision, PermissionError>;

    fn add_rule(&self, rule: PermissionRule);
    fn rules(&self) -> &[PermissionRule];
}

/// 权限模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionMode {
    Inherit,
    Strict,
    ReadOnly,
}