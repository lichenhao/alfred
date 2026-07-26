//! Verification 相关纯数据类型
//!
//! 注意：AcceptanceSpec 的完整版含 `hard_gates: Vec<Box<dyn AcceptanceCheck>>`，
//! 这是 trait 对象，不属于 proto。proto 版仅含纯数据部分。

use serde::{Deserialize, Serialize};

/// 验收标准
/// 注意：完整版含 `hard_gates: Vec<Box<dyn AcceptanceCheck>>`（core 层）。
/// proto 版省略 trait 对象字段。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AcceptanceSpec {
    pub criteria: Vec<Criterion>,
    pub judge: Option<JudgeConfig>,
    pub verification_agent: bool,
}

/// 验收标准项
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Criterion {
    pub description: String,
    pub check_name: String,
    pub required: bool,
}

/// LLM Judge 配置
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JudgeConfig {
    pub model: String,
    pub prompt_template: String,
    pub max_retries: u32,
}

/// 验证结果
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum VerificationResult {
    Pass { evidence: Vec<Evidence> },
    Fail { evidence: Vec<Evidence>, reason: String },
    Inconclusive,
}

/// 证据
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Evidence {
    pub check_name: String,
    pub passed: bool,
    pub output: String,
    pub artifacts: Vec<ArtifactRef>,
}

/// 工件引用
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArtifactRef {
    pub path: String,
    pub kind: String,
    pub hash: Option<String>,
}

/// 检查结果（AcceptanceCheck::run 的返回值）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckResult {
    pub passed: bool,
    pub output: String,
    pub artifacts: Vec<ArtifactRef>,
}

/// 验证请求
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerificationRequest {
    pub spec: AcceptanceSpec,
    pub session_id: crate::session::SessionId,
}