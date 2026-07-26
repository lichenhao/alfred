//! Permission 相关纯数据类型

use serde::{Deserialize, Serialize};

/// 权限请求
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PermissionRequest {
    pub tool_name: String,
    pub scope: PermissionScope,
    pub target: String,
    pub input: serde_json::Value,
}

/// 权限作用域
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum PermissionScope {
    Read,
    Write,
    Exec,
    Net,
    Mcp,
}

/// 权限决策
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PermissionDecision {
    Allow,
    Deny { reason: String },
    Ask,
}

/// 权限规则
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PermissionRule {
    pub scope: PermissionScope,
    pub pattern: String,
    pub decision: PermissionDecision,
    pub source: String,
}

/// 风险等级
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskLevel {
    Safe,
    Low,
    Medium,
    High,
    Critical,
}

/// 权限确认面板选项
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PermissionOption {
    pub label: String,
    pub action: PermissionAction,
    pub is_default: bool,
}

/// 权限动作
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PermissionAction {
    AllowOnce,
    AlwaysAllow { scope_pattern: String },
    DenyOnce,
    AlwaysDeny { scope_pattern: String },
}

/// 权限确认响应
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PermissionResponse {
    pub action: PermissionAction,
    pub remember: bool,
}