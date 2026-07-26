//! Lease 续期 — soldier 长任务的心跳续租约
//!
//! soldier 执行长任务时定期心跳续租约，超时才释放。

use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use parking_lot::Mutex;
use tokio::time;
use tracing::{info, warn};

use crate::battlefield::AgentId;

/// 租约
#[derive(Debug, Clone)]
pub struct Lease {
    pub agent_id: AgentId,
    pub task_id: String,
    pub granted_at: Instant,
    pub expires_at: Instant,
    pub renewals: u32,
}

impl Lease {
    pub fn new(agent_id: AgentId, task_id: String, duration: Duration) -> Self {
        let now = Instant::now();
        Self {
            agent_id,
            task_id,
            granted_at: now,
            expires_at: now + duration,
            renewals: 0,
        }
    }

    /// 是否已过期
    pub fn is_expired(&self) -> bool {
        Instant::now() >= self.expires_at
    }

    /// 剩余时间
    pub fn remaining(&self) -> Duration {
        self.expires_at.saturating_duration_since(Instant::now())
    }

    /// 续期
    pub fn renew(&mut self, duration: Duration) {
        self.expires_at = Instant::now() + duration;
        self.renewals += 1;
    }
}

/// 租约管理器
pub struct LeaseManager {
    leases: DashMap<String, Lease>, // key = task_id
    default_duration: Duration,
    max_renewals: u32,
}

impl LeaseManager {
    pub fn new(default_duration: Duration) -> Self {
        Self {
            leases: DashMap::new(),
            default_duration,
            max_renewals: 10,
        }
    }

    /// 授予租约
    pub fn grant(&self, agent_id: &AgentId, task_id: &str) -> Lease {
        let lease = Lease::new(agent_id.clone(), task_id.to_string(), self.default_duration);
        self.leases.insert(task_id.to_string(), lease.clone());
        info!("lease granted: task={} agent={}", task_id, agent_id);
        lease
    }

    /// 续期租约
    pub fn renew(&self, task_id: &str) -> Result<Lease, LeaseError> {
        let mut lease = self.leases.get_mut(task_id)
            .ok_or(LeaseError::NotFound)?;

        if lease.is_expired() {
            warn!("lease expired, cannot renew: task={}", task_id);
            return Err(LeaseError::Expired);
        }

        if lease.renewals >= self.max_renewals {
            warn!("max renewals reached: task={}", task_id);
            return Err(LeaseError::MaxRenewalsReached);
        }

        lease.renew(self.default_duration);
        let renewed = lease.clone();
        info!("lease renewed: task={} renewals={}", task_id, renewed.renewals);
        Ok(renewed)
    }

    /// 释放租约（任务完成）
    pub fn release(&self, task_id: &str) -> Option<Lease> {
        let removed = self.leases.remove(task_id).map(|(_, l)| l);
        if removed.is_some() {
            info!("lease released: task={}", task_id);
        }
        removed
    }

    /// 检查并清理过期租约
    pub fn cleanup_expired(&self) -> Vec<Lease> {
        let mut expired = Vec::new();
        let expired_keys: Vec<String> = self.leases.iter()
            .filter(|e| e.value().is_expired())
            .map(|e| e.key().clone())
            .collect();

        for key in expired_keys {
            if let Some((_, lease)) = self.leases.remove(&key) {
                warn!("lease expired and removed: task={}", key);
                expired.push(lease);
            }
        }
        expired
    }

    /// 获取租约
    pub fn get(&self, task_id: &str) -> Option<Lease> {
        self.leases.get(task_id).map(|l| l.clone())
    }

    /// 活跃租约数
    pub fn active_count(&self) -> usize {
        self.leases.iter().filter(|e| !e.value().is_expired()).count()
    }

    /// 启动后台清理任务
    pub fn start_cleanup_loop(self: Arc<Self>, interval: Duration) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut ticker = time::interval(interval);
            loop {
                ticker.tick().await;
                let expired = self.cleanup_expired();
                if !expired.is_empty() {
                    warn!("cleaned up {} expired leases", expired.len());
                }
            }
        })
    }
}

/// 租约错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum LeaseError {
    #[error("lease not found")]
    NotFound,
    #[error("lease expired")]
    Expired,
    #[error("max renewals reached")]
    MaxRenewalsReached,
}

impl Default for LeaseManager {
    fn default() -> Self {
        Self::new(Duration::from_secs(300)) // 5 分钟默认租约
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;

    #[test]
    fn test_grant_and_get_lease() {
        let mgr = LeaseManager::new(Duration::from_secs(60));
        let lease = mgr.grant(&"agent-1".to_string(), "task-1");

        assert!(!lease.is_expired());
        assert!(lease.remaining() > Duration::from_secs(50));

        let got = mgr.get("task-1").unwrap();
        assert_eq!(got.agent_id, "agent-1");
    }

    #[test]
    fn test_renew_lease() {
        let mgr = LeaseManager::new(Duration::from_millis(100));

        // 等待一点时间让 original expiry 接近
        sleep(Duration::from_millis(50));
        let renewed = mgr.renew("task-1").unwrap_err();
        // 需要先 grant
        let _ = mgr.grant(&"agent-1".to_string(), "task-1");

        sleep(Duration::from_millis(50));
        let renewed = mgr.renew("task-1").unwrap();
        assert_eq!(renewed.renewals, 1);
        assert!(renewed.remaining() > Duration::from_millis(50));
    }

    #[test]
    fn test_release_lease() {
        let mgr = LeaseManager::new(Duration::from_secs(60));
        mgr.grant(&"agent-1".to_string(), "task-1");

        let released = mgr.release("task-1");
        assert!(released.is_some());
        assert!(mgr.get("task-1").is_none());
    }

    #[test]
    fn test_expired_lease_cannot_renew() {
        let mgr = LeaseManager::new(Duration::from_millis(10));
        mgr.grant(&"agent-1".to_string(), "task-1");

        sleep(Duration::from_millis(20));
        let result = mgr.renew("task-1");
        assert!(matches!(result, Err(LeaseError::Expired)));
    }

    #[test]
    fn test_cleanup_expired() {
        let mgr = LeaseManager::new(Duration::from_millis(10));
        mgr.grant(&"agent-1".to_string(), "task-1");
        mgr.grant(&"agent-2".to_string(), "task-2");

        assert_eq!(mgr.active_count(), 2);

        sleep(Duration::from_millis(20));
        let expired = mgr.cleanup_expired();
        assert_eq!(expired.len(), 2);
        assert_eq!(mgr.active_count(), 0);
    }

    #[test]
    fn test_max_renewals() {
        let mgr = LeaseManager::new(Duration::from_secs(60));
        // 设置 max_renewals=10（默认）
        mgr.grant(&"agent-1".to_string(), "task-1");

        for _ in 0..10 {
            mgr.renew("task-1").unwrap();
        }

        let result = mgr.renew("task-1");
        assert!(matches!(result, Err(LeaseError::MaxRenewalsReached)));
    }

    #[test]
    fn test_release_nonexistent() {
        let mgr = LeaseManager::new(Duration::from_secs(60));
        assert!(mgr.release("nonexistent").is_none());
    }

    #[test]
    fn test_renew_nonexistent() {
        let mgr = LeaseManager::new(Duration::from_secs(60));
        let result = mgr.renew("nonexistent");
        assert!(matches!(result, Err(LeaseError::NotFound)));
    }
}