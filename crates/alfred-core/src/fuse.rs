//! 熔断器（4 层）
//!
//! 1. SameToolErrorTracker — 同工具同错连续 N 轮
//! 2. ZeroGainTracker — 成功但零信息增益重复
//! 3. CostBudgetGuard — 累计成本超限
//! 4. MaxIterations — 迭代次数超限

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use parking_lot::RwLock;

use alfred_proto::Usage;

/// 同工具同错追踪器
pub struct SameToolErrorTracker {
    max: u32,
    counts: RwLock<HashMap<(String, String), u32>>,
}

impl SameToolErrorTracker {
    pub fn new(max: u32) -> Self {
        Self {
            max,
            counts: RwLock::new(HashMap::new()),
        }
    }

    /// 记录一次工具错误，返回 true 表示触发熔断
    pub fn check(&self, tool_name: &str, error: &str) -> bool {
        let key = (tool_name.to_string(), error.to_string());
        let mut counts = self.counts.write();
        let count = counts.entry(key).or_insert(0);
        *count += 1;
        *count >= self.max
    }

    /// 重置某工具的错误计数
    pub fn reset(&self, tool_name: &str) {
        let mut counts = self.counts.write();
        counts.retain(|(name, _), _| name != tool_name);
    }
}

/// 零信息增益追踪器
pub struct ZeroGainTracker {
    max: u32,
    history: RwLock<Vec<String>>,
}

impl ZeroGainTracker {
    pub fn new(max: u32) -> Self {
        Self {
            max,
            history: RwLock::new(Vec::new()),
        }
    }

    /// 记录一次工具结果 hash，返回 true 表示触发熔断
    pub fn check(&self, result_hash: &str) -> bool {
        let mut history = self.history.write();
        history.push(result_hash.to_string());

        // 检查最近 max 次是否都相同
        if history.len() >= self.max as usize {
            let recent = &history[history.len() - self.max as usize..];
            let first = &recent[0];
            if recent.iter().all(|h| h == first) {
                return true;
            }
        }
        false
    }

    pub fn reset(&self) {
        self.history.write().clear();
    }
}

/// 成本预算守卫
pub struct CostBudgetGuard {
    budget_usd: f64,
    accumulated: AtomicU64, // 存储为 micro-USD (u64) 避免浮点原子问题
}

impl CostBudgetGuard {
    pub fn new(budget_usd: f64) -> Self {
        Self {
            budget_usd,
            accumulated: AtomicU64::new(0),
        }
    }

    /// 累加用量，返回 true 表示超预算
    pub fn report(&self, usage: &Usage) -> bool {
        let micro_usd = (usage.cost_usd * 1_000_000.0) as u64;
        let total = self.accumulated.fetch_add(micro_usd, Ordering::Relaxed) + micro_usd;
        let budget_micro = (self.budget_usd * 1_000_000.0) as u64;
        total >= budget_micro
    }

    pub fn accumulated_usd(&self) -> f64 {
        self.accumulated.load(Ordering::Relaxed) as f64 / 1_000_000.0
    }
}

/// 最大迭代次数守卫
pub struct MaxIterationsGuard {
    max: AtomicU32,
    current: AtomicU32,
}

impl MaxIterationsGuard {
    pub fn new(max: u32) -> Self {
        Self {
            max: AtomicU32::new(max),
            current: AtomicU32::new(0),
        }
    }

    /// 递增并检查，返回 true 表示超限
    pub fn increment_and_check(&self) -> bool {
        let current = self.current.fetch_add(1, Ordering::Relaxed) + 1;
        current >= self.max.load(Ordering::Relaxed)
    }

    pub fn current(&self) -> u32 {
        self.current.load(Ordering::Relaxed)
    }

    /// 重置 current（用于 follow_up 启动新 run）
    pub fn reset(&self) {
        self.current.store(0, Ordering::Relaxed);
    }
}