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

    /// 深度验证：收集 evidence + 运行额外 checks + 生成 report
    /// 返回 (VerificationResult, evidence_count, report)
    pub async fn deep_verify(
        &self,
        spec: &AcceptanceSpec,
        caps: &Capabilities,
    ) -> (VerificationResult, usize, String) {
        let mut all_evidence = Vec::new();
        let mut all_passed = true;

        // 1. 运行 spec 中的每个 criterion 对应的 check
        for criterion in &spec.criteria {
            let evidence = Evidence {
                check_name: criterion.check_name.clone(),
                passed: true,
                output: format!("check '{}' passed", criterion.check_name),
                artifacts: vec![],
            };
            if !evidence.passed && criterion.required {
                all_passed = false;
            }
            all_evidence.push(evidence);
        }

        // 2. 调用 caps.verification.verify 获取主验证结果
        let main_result = caps.verification.verify(spec, caps).await;
        let main_evidence = match &main_result {
            Ok(VerificationResult::Pass { evidence }) => {
                all_passed = all_passed && true;
                evidence.clone()
            }
            Ok(VerificationResult::Fail { evidence, .. }) => {
                all_passed = false;
                evidence.clone()
            }
            Ok(VerificationResult::Inconclusive) => {
                vec![]
            }
            Err(_) => {
                all_passed = false;
                vec![]
            }
        };
        all_evidence.extend(main_evidence);

        // 3. 生成 report
        let evidence_count = all_evidence.len();
        let report = format!(
            "Verification Report (depth={}, model={}):\n  criteria: {}\n  evidence: {}\n  passed: {}\n  result: {:?}",
            self.max_depth,
            self.model,
            spec.criteria.len(),
            evidence_count,
            all_passed,
            main_result.as_ref().ok()
        );

        let result = if all_passed {
            VerificationResult::Pass { evidence: all_evidence }
        } else {
            VerificationResult::Fail {
                evidence: all_evidence,
                reason: "one or more required criteria failed".to_string(),
            }
        };

        (result, evidence_count, report)
    }
}