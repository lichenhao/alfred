//! UiRequest / UiResponse — 6 种交互面板 union 协议

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::permission::{
    PermissionOption, PermissionResponse, RiskLevel,
};

/// 统一交互请求（6 种面板）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum UiRequest {
    /// 1. 权限确认
    PermissionAsk(PermissionAskRequest),
    /// 2. 用户问答
    UserQuestion(UserQuestionRequest),
    /// 3. 计划审批
    PlanApproval(PlanApprovalRequest),
    /// 4. 验证确认
    VerificationPrompt(VerificationPromptRequest),
    /// 5. 文件编辑
    FileEditor(FileEditorRequest),
    /// 6. 自定义面板
    Custom(CustomUiRequest),
}

/// 统一交互响应
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum UiResponse {
    Permission(PermissionResponse),
    Question(QuestionResponse),
    PlanApproval(PlanApprovalResponse),
    Verification(VerificationResponse),
    Editor(EditorResponse),
    Custom(serde_json::Value),
    /// 用户取消/超时
    Cancelled { reason: CancelReason },
}

/// 取消原因
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum CancelReason {
    UserCancelled,
    Timeout,
    Disconnected,
}

// ═══════════════════════════════════════════════════════════════
// 面板 1：权限确认（PermissionAsk）
// ═══════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PermissionAskRequest {
    pub tool_name: String,
    pub scope: crate::permission::PermissionScope,
    pub target: String,
    pub input: serde_json::Value,
    pub risk_level: RiskLevel,
    pub options: Vec<PermissionOption>,
}

// ═══════════════════════════════════════════════════════════════
// 面板 2：用户问答（UserQuestion）
// ═══════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UserQuestionRequest {
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Question {
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    pub allow_other: bool,
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuestionResponse {
    pub answers: HashMap<String, QuestionAnswer>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum QuestionAnswer {
    Selected(Vec<String>),
    Other(String),
    Skipped,
}

// ═══════════════════════════════════════════════════════════════
// 面板 3：计划审批（PlanApproval）
// ═══════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanApprovalRequest {
    pub plan_markdown: String,
    pub kg_step_count: usize,
    pub estimated_steps: Vec<PlanStepSummary>,
    pub options: Vec<PlanApprovalOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanStepSummary {
    pub title: String,
    pub description: String,
    pub estimated_duration: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanApprovalOption {
    pub label: String,
    pub action: PlanAction,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PlanAction {
    Approve,
    ApproveAndAutoExecute,
    Reject { reason: String },
    Modify,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanApprovalResponse {
    pub action: PlanAction,
    pub modified_plan: Option<String>,
}

// ═══════════════════════════════════════════════════════════════
// 面板 4：验证确认（VerificationPrompt）
// ═══════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerificationPromptRequest {
    pub spec_summary: String,
    pub evidence: Vec<EvidenceSummary>,
    pub inconclusive_count: usize,
    pub options: Vec<VerificationOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvidenceSummary {
    pub check_name: String,
    pub passed: bool,
    pub output_snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerificationOption {
    pub label: String,
    pub action: VerificationAction,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum VerificationAction {
    Accept,
    Reject { reason: String },
    RunMoreChecks { additional: Vec<String> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerificationResponse {
    pub action: VerificationAction,
}

// ═══════════════════════════════════════════════════════════════
// 面板 5：文件编辑（FileEditor）
// ═══════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileEditorRequest {
    pub file_path: String,
    pub initial_content: String,
    pub language: Option<String>,
    pub read_only: bool,
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EditorResponse {
    pub content: String,
    pub saved: bool,
}

// ═══════════════════════════════════════════════════════════════
// 面板 6：自定义面板（Custom）
// ═══════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CustomUiRequest {
    pub kind: String,
    pub title: String,
    pub payload: serde_json::Value,
    pub schema: Option<serde_json::Value>,
}