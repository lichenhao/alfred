//! InjectionChannels + SteerRequest + QueueMode + SteerPropagation
//!
//! 三种注入模式：Steer (inter-turn), Interrupt (in-stream), FollowUp (post-run)
//! 注意：InjectionChannels 含 mpsc::Receiver + CancellationToken，属于 core。

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// 注入通道集合
pub struct InjectionChannels {
    pub steer: mpsc::Receiver<SteerRequest>,
    pub interrupt: CancellationToken,
    pub follow_up: mpsc::Receiver<String>,
    pub next_turn: mpsc::Receiver<String>,
    pub mode: QueueMode,
    pub steer_propagation: SteerPropagation,
}

/// Steer 请求
#[derive(Debug, Clone)]
pub struct SteerRequest {
    pub text: String,
    pub propagate_to_subagent: Option<bool>,
}

/// 队列模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueMode {
    All,
    OneAtATime,
}

/// Steer 传播策略
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteerPropagation {
    None,
    ForwardToSubagent,
}

/// 中断点信息
#[derive(Debug, Clone)]
pub struct InterruptionPoint {
    pub turn: u32,
    pub yielded_text: String,
    pub pending_tool_uses: Vec<String>,
}