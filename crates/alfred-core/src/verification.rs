//! VerificationEngine trait + AcceptanceCheck + CheckResult
//!
//! 验证引擎负责完成判定：确定性检查有 veto 权，LLM judge 仅 advisory。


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

/// PassthroughVerificationEngine — 无验证能力的诚实实现
/// 返回 Inconclusive 表示"无法验证"，而非伪装通过/失败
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

    fn register_check(&self, _check: Box<dyn AcceptanceCheck>) {
        tracing::warn!("verification check registration ignored — no verification engine configured");
    }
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
        // 1. 调用 caps.verification.verify 获取主验证结果
        //    verify 内部运行所有注册的 AcceptanceCheck，收集真实 evidence
        let main_result = caps.verification.verify(spec, caps).await;

        let (all_passed, all_evidence) = match &main_result {
            Ok(VerificationResult::Pass { evidence }) => {
                (true, evidence.clone())
            }
            Ok(VerificationResult::Fail { evidence, .. }) => {
                (false, evidence.clone())
            }
            Ok(VerificationResult::Inconclusive) => {
                // 无注册 check → 无法确定性判定
                // 记录每个 required criterion 为未验证
                let evidence: Vec<Evidence> = spec.criteria.iter().map(|c| Evidence {
                    check_name: c.check_name.clone(),
                    passed: false,
                    output: format!("criterion '{}' not verified (no check registered)", c.check_name),
                    artifacts: vec![],
                }).collect();
                (false, evidence)
            }
            Err(e) => {
                // verify 自身报错 → 全部 criterion 标记为失败
                let evidence: Vec<Evidence> = spec.criteria.iter().map(|c| Evidence {
                    check_name: c.check_name.clone(),
                    passed: false,
                    output: format!("verification engine error: {:?}", e),
                    artifacts: vec![],
                }).collect();
                (false, evidence)
            }
        };

        // 2. 生成 report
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