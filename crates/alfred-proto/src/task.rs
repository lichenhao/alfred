//! Task / Plan 相关纯数据类型

use serde::{Deserialize, Serialize};

/// 任务 ID（强类型 newtype）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct TaskId(pub String);

impl TaskId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    pub fn nil() -> Self {
        Self(String::new())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for TaskId {
    fn default() -> Self {
        Self::new()
    }
}

/// DAG ID（强类型 newtype）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct DagId(pub String);

impl DagId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for DagId {
    fn default() -> Self {
        Self::new()
    }
}

/// 任务状态
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum TaskStatus {
    Pending,
    Ready,
    Running,
    Done,
    Failed,
    Skipped,
}

/// DAG 中的任务节点
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TaskNode {
    pub id: TaskId,
    pub step_index: usize,
    pub status: TaskStatus,
    pub deps: Vec<usize>,
}

/// 提议的计划（Plan 模式输出）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProposedPlan {
    pub title: String,
    pub steps: Vec<PlanStep>,
    pub truncated: bool,
}

/// 计划步骤
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanStep {
    pub text: String,
    pub deps: Vec<usize>,
}

/// 已提交的计划（DAG 落盘后）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CommittedPlan {
    pub dag_id: DagId,
    pub root_task_id: TaskId,
    pub steps_committed: usize,
    pub incomplete: bool,
}