//! VerificationEngine trait + AcceptanceCheck + CheckResult
//!
//! 验证引擎负责完成判定：确定性检查有 veto 权，LLM judge 仅 advisory。

use std::sync::Arc;

use async_trait::async_trait;

use alfred_proto::{AcceptanceSpec, ArtifactRef, Evidence, VerificationError, VerificationResult};

use crate::capability::Capabilities;

/// 验证引擎 trait
#[async_trait]
pub trait VerificationEngine: Send + Sync {
    async fn verify(
        &self,
        spec: &AcceptanceSpec,
        caps: &Capabilities,
    ) -> Result<VerificationResult, VerificationError>;

    fn register_check(&self, check: Box<dyn AcceptanceCheck>);
}

/// 验收检查 trait（确定性检查有 veto 权）
#[async_trait]
pub trait AcceptanceCheck: Send + Sync {
    fn name(&self) -> &str;
    async fn run(&self, caps: &Capabilities) -> Result<CheckResult, VerificationError>;
    fn is_deterministic(&self) -> bool; // true = veto 权
}

/// 检查结果
#[derive(Debug, Clone)]
pub struct CheckResult {
    pub passed: bool,
    pub output: String,
    pub artifacts: Vec<ArtifactRef>,
}

/// Noop 实现
pub struct NoopVerificationEngine;

#[async_trait]
impl VerificationEngine for NoopVerificationEngine {
    async fn verify(
        &self,
        _spec: &AcceptanceSpec,
        _caps: &Capabilities,
    ) -> Result<VerificationResult, VerificationError> {
        Ok(VerificationResult::Inconclusive)
    }

    fn register_check(&self, _check: Box<dyn AcceptanceCheck>) {}
}

/// VerificationAgent — 深度验证子代理
pub struct VerificationAgent {
    pub model: String,
    pub max_depth: u32,
}

impl VerificationAgent {
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_string(),
            max_depth: 3,
        }
    }
}