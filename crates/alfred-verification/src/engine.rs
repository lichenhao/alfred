//! DefaultVerificationEngine — 完成判定引擎实现
//!
//! verify 流程（参照 ARCHITECTURE.md §15.5）：
//! 1. 运行所有 registered checks
//! 2. deterministic check fail → Fail（veto）
//! 3. 非 deterministic check fail → 记录但不 veto（advisory）
//! 4. 全部 pass → Pass（收集 evidence）
//! 5. 无 check → Inconclusive
//!
//! LLM Judge：当前为 advisory-only 占位实现（不实际调用 LLM，见 issues/P-09）。
//! judge 配置存在时，若 `verification_agent == true` 也仅作为 advisory 证据参与，
//! 不行使 veto 权——确定性检查是唯一的 veto 源。

use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use tracing::{debug, warn};

use alfred_core::{AcceptanceCheck, Capabilities, VerificationEngine};
use alfred_proto::{AcceptanceSpec, Evidence, VerificationError, VerificationResult};

/// 默认完成判定引擎。
///
/// 通过 `register_check` 注册 `AcceptanceCheck` 实例；
/// `verify` 按注册顺序运行所有 check，应用 deterministic veto 语义。
pub struct DefaultVerificationEngine {
    checks: RwLock<Vec<Arc<dyn AcceptanceCheck>>>,
}

impl DefaultVerificationEngine {
    pub fn new() -> Self {
        Self {
            checks: RwLock::new(Vec::new()),
        }
    }

    /// 构造并预注册一组 check。
    pub fn with_checks(checks: Vec<Box<dyn AcceptanceCheck>>) -> Self {
        Self {
            checks: RwLock::new(checks.into_iter().map(Arc::from).collect()),
        }
    }

    /// 当前已注册的 check 数量。
    pub fn check_count(&self) -> usize {
        self.checks.read().len()
    }
}

impl Default for DefaultVerificationEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VerificationEngine for DefaultVerificationEngine {
    async fn verify(
        &self,
        _spec: &AcceptanceSpec,
        caps: &Capabilities,
    ) -> Result<VerificationResult, VerificationError> {
        // 快照 check 列表为 Arc（释放读锁，避免 .await 跨越锁持有时导致 !Send）。
        let checks: Vec<Arc<dyn AcceptanceCheck>> = {
            let guard = self.checks.read();
            guard.iter().cloned().collect()
        };

        // 无 check → Inconclusive
        if checks.is_empty() {
            debug!("no checks registered → Inconclusive");
            return Ok(VerificationResult::Inconclusive);
        }

        let mut evidence: Vec<Evidence> = Vec::new();
        let mut veto_reason: Option<String> = None;

        for check in &checks {
            let name = check.name().to_string();
            let deterministic = check.is_deterministic();

            let result = match check.run(caps).await {
                Ok(r) => r,
                Err(e) => {
                    // check 自身报错：deterministic check 视为 fail（veto），
                    // 非 deterministic 仅记录 warn，不影响最终判定。
                    let msg = format!("check `{}` error: {:?}", name, e);
                    warn!(check = %name, error = ?e, "check returned error");
                    evidence.push(Evidence {
                        check_name: name.clone(),
                        passed: false,
                        output: msg.clone(),
                        artifacts: vec![],
                    });
                    if deterministic && veto_reason.is_none() {
                        veto_reason = Some(msg);
                    }
                    continue;
                }
            };

            let passed = result.passed;
            evidence.push(Evidence {
                check_name: name.clone(),
                passed,
                output: result.output.clone(),
                artifacts: result.artifacts.clone(),
            });

            if !passed && deterministic && veto_reason.is_none() {
                veto_reason = Some(format!("deterministic check `{}` failed", name));
            }
        }

        if let Some(reason) = veto_reason {
            debug!(reason = %reason, "verification vetoed by deterministic check");
            return Ok(VerificationResult::Fail { evidence, reason });
        }

        // 无 veto：返回 Pass（含全部 evidence）。
        // 非 deterministic check 的 fail 已记录在 evidence 中，但不影响最终判定。
        debug!(evidence_count = evidence.len(), "verification passed");
        Ok(VerificationResult::Pass { evidence })
    }

    fn register_check(&self, check: Box<dyn AcceptanceCheck>) {
        debug!(check = check.name(), "registered acceptance check");
        self.checks.write().push(Arc::from(check));
    }
}