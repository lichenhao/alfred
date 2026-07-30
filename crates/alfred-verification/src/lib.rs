//! alfred-verification — 完成判定引擎
//!
//! 实现 `DefaultVerificationEngine`，遵循 §6.10 / §15 的完成判定模型：
//! - 确定性检查（`is_deterministic == true`）有 veto 权：任一 fail → `VerificationResult::Fail`
//! - 非 deterministic check（如 LLM judge）仅 advisory：fail 不影响最终结果
//! - 全部 deterministic + advisory pass → `Pass`（收集 evidence）
//! - 无 check 注册 → `Inconclusive`
//!
//! 内置 checks：`CargoTestCheck` / `FileExistsCheck` / `NoSyntaxErrorCheck`。

mod checks;
mod engine;

pub use checks::{CargoTestCheck, FileExistsCheck, LlmJudgeCheck, NoSyntaxErrorCheck};
pub use engine::DefaultVerificationEngine;

// Re-export core/proto types for downstream consumers
pub use alfred_core::{AcceptanceCheck, CheckResult, VerificationAgent, VerificationEngine};
pub use alfred_proto::{
    AcceptanceSpec, ArtifactRef, Criterion, Evidence, JudgeConfig, VerificationError,
    VerificationResult,
};