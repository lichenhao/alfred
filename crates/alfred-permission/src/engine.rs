//! `DefaultPermissionEngine` — deny-first + always_allow + protected paths
//!
//! 决策流程（参照 metacodes-extract §6 fail-safe decide）：
//! 1. **protected paths 硬门**：受保护路径直接 `Deny`（最高优先级）
//! 2. **deny-first**：遍历所有 deny 规则，任一匹配即 `Deny`
//! 3. **allow 规则**：遍历 allow 规则，首个匹配返回 `Allow`
//! 4. **fail-safe**：未匹配 → `Deny`（headless / 非交互默认拒，绝不弹窗）
//!
//! always_allow 持久化：调用方在收到用户 `AlwaysAllow` 响应后，通过 `add_rule`
//! 写入一条 `Allow` 规则；后续匹配命中即直接放行。

use async_trait::async_trait;
use parking_lot::RwLock;

use alfred_core::{Capabilities, PermissionEngine};
use alfred_proto::{
    PermissionDecision, PermissionError, PermissionRequest, PermissionRule,
};

use crate::matcher::rule_matches;
use crate::protected::ProtectedPaths;

/// 默认权限引擎
pub struct DefaultPermissionEngine {
    rules: RwLock<Vec<PermissionRule>>,
    /// 规则快照缓存，用于实现 `rules() -> &[PermissionRule]`。
    /// 每次 `add_rule` 后重建快照（通过 `Box::leak` 固定地址）。
    /// leak 量与 add_rule 调用次数成正比——permission 规则数量有限且会话级，
    /// 可接受。
    snapshot: RwLock<&'static [PermissionRule]>,
    protected: ProtectedPaths,
    /// fail-safe 默认决策：未匹配规则时返回 `Deny`。
    fail_safe: RwLock<PermissionDecision>,
}

impl DefaultPermissionEngine {
    /// 创建引擎，使用平台默认受保护路径集 + fail-safe `Deny`。
    pub fn new() -> Self {
        Self::with_protected(ProtectedPaths::default_for_platform())
    }

    /// 使用自定义受保护路径集创建引擎。
    pub fn with_protected(protected: ProtectedPaths) -> Self {
        Self {
            rules: RwLock::new(Vec::new()),
            snapshot: RwLock::new(&[]),
            protected,
            fail_safe: RwLock::new(PermissionDecision::Deny {
                reason: "no matching rule (fail-safe deny)".to_string(),
            }),
        }
    }

    /// 设置 fail-safe 默认决策（测试用）。
    pub fn set_fail_safe(&self, decision: PermissionDecision) {
        *self.fail_safe.write() = decision;
    }

    /// 清空所有规则。
    pub fn clear_rules(&self) {
        let mut rules = self.rules.write();
        rules.clear();
        *self.snapshot.write() = &[];
    }

    /// 规则快照（owned，无 leak 语义）
    pub fn snapshot_owned(&self) -> Vec<PermissionRule> {
        self.rules.read().clone()
    }

    /// 受保护路径集引用
    pub fn protected(&self) -> &ProtectedPaths {
        &self.protected
    }

    /// 内部决策：按规则优先级评估
    fn evaluate(&self, req: &PermissionRequest) -> Option<PermissionDecision> {
        // 1. protected paths 硬门
        if self.protected.is_protected(req.scope, &req.target) {
            return Some(ProtectedPaths::protected_decision());
        }

        let rules = self.rules.read();
        // 2. deny-first：先扫描所有 deny 规则
        for rule in rules.iter() {
            if matches!(rule.decision, PermissionDecision::Deny { .. })
                && rule_matches(rule, &req.target)
            {
                return Some(rule.decision.clone());
            }
        }
        // 3. allow 规则：first-match-wins
        for rule in rules.iter() {
            if matches!(rule.decision, PermissionDecision::Allow)
                && rule_matches(rule, &req.target)
            {
                return Some(PermissionDecision::Allow);
            }
        }
        // 4. 显式 ask 规则
        for rule in rules.iter() {
            if matches!(rule.decision, PermissionDecision::Ask) && rule_matches(rule, &req.target)
            {
                return Some(PermissionDecision::Ask);
            }
        }
        None
    }

    fn rebuild_snapshot(&self, rules: &[PermissionRule]) {
        let boxed: Box<[PermissionRule]> = rules.to_vec().into_boxed_slice();
        let leaked: &'static [PermissionRule] = Box::leak(boxed);
        *self.snapshot.write() = leaked;
    }
}

impl Default for DefaultPermissionEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl PermissionEngine for DefaultPermissionEngine {
    async fn check(
        &self,
        req: &PermissionRequest,
        _caps: &Capabilities,
    ) -> Result<PermissionDecision, PermissionError> {
        if let Some(decision) = self.evaluate(req) {
            tracing::debug!(
                tool = %req.tool_name,
                scope = ?req.scope,
                target = %req.target,
                decision = ?decision,
                "permission decision"
            );
            return Ok(decision);
        }
        let fallback = self.fail_safe.read().clone();
        tracing::warn!(
            tool = %req.tool_name,
            scope = ?req.scope,
            target = %req.target,
            "no matching permission rule — fail-safe deny"
        );
        Ok(fallback)
    }

    fn add_rule(&self, rule: PermissionRule) {
        tracing::debug!(
            scope = ?rule.scope,
            pattern = %rule.pattern,
            decision = ?rule.decision,
            source = %rule.source,
            "permission rule added"
        );
        let mut rules = self.rules.write();
        rules.push(rule);
        self.rebuild_snapshot(&rules);
    }

    fn rules(&self) -> &[PermissionRule] {
        *self.snapshot.read()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;
    use alfred_proto::PermissionScope;

    #[tokio::test]
    async fn deny_first_blocks_allow() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![]));
        engine.add_rule(allow_rule(PermissionScope::Write, "docs/**"));
        engine.add_rule(deny_rule(PermissionScope::Write, "docs/secret/**"));
        let caps = noop_caps();
        let req = write_req("Write", "docs/secret/key.pem");
        let d = engine.check(&req, &caps).await.unwrap();
        assert!(is_deny(&d), "deny rule must override allow");
    }

    #[tokio::test]
    async fn allow_rule_matches() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![]));
        engine.add_rule(allow_rule(PermissionScope::Read, "src/**/*.rs"));
        let caps = noop_caps();
        let req = read_req("Read", "src/a/b/main.rs");
        assert_eq!(
            engine.check(&req, &caps).await.unwrap(),
            PermissionDecision::Allow
        );
    }

    #[tokio::test]
    async fn fail_safe_deny_when_unmatched() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![]));
        let caps = noop_caps();
        let req = write_req("Write", "/tmp/unknown.txt");
        let d = engine.check(&req, &caps).await.unwrap();
        assert!(is_deny(&d));
    }

    #[tokio::test]
    async fn protected_paths_override_user_allow() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![
            "/home/u/.ssh".to_string(),
        ]));
        engine.add_rule(allow_rule(PermissionScope::Read, "/home/u/.ssh/**"));
        let caps = noop_caps();
        let req = read_req("Read", "/home/u/.ssh/id_rsa");
        let d = engine.check(&req, &caps).await.unwrap();
        assert!(is_deny(&d), "protected path must override user allow");
    }

    #[tokio::test]
    async fn always_allow_persists_via_add_rule() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![]));
        let caps = noop_caps();
        let req = exec_req("Bash", "npm run build");
        // 首次：未匹配 → deny
        assert!(is_deny(&engine.check(&req, &caps).await.unwrap()));
        // 用户选择 AlwaysAllow(npm run:*) → 调用方写入规则
        engine.add_rule(allow_rule(PermissionScope::Exec, "npm run:*"));
        // 再次：命中 allow
        assert_eq!(
            engine.check(&req, &caps).await.unwrap(),
            PermissionDecision::Allow
        );
        // 相同前缀的其它命令也放行
        let req2 = exec_req("Bash", "npm run test");
        assert_eq!(
            engine.check(&req2, &caps).await.unwrap(),
            PermissionDecision::Allow
        );
    }

    #[tokio::test]
    async fn rule_priority_first_match_wins() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![]));
        engine.add_rule(allow_rule(PermissionScope::Write, "docs/**"));
        engine.add_rule(deny_rule(PermissionScope::Write, "docs/secret/**"));
        let caps = noop_caps();
        // deny-first 语义保证 deny 命中
        let req = write_req("Write", "docs/secret/x");
        assert!(is_deny(&engine.check(&req, &caps).await.unwrap()));
        // 但 docs/public 命中 allow
        let req2 = write_req("Write", "docs/public/x");
        assert_eq!(
            engine.check(&req2, &caps).await.unwrap(),
            PermissionDecision::Allow
        );
    }

    #[tokio::test]
    async fn net_domain_deny_overrides_allow() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![]));
        engine.add_rule(allow_rule(PermissionScope::Net, "*.github.com"));
        engine.add_rule(deny_rule(PermissionScope::Net, "evil.github.com"));
        let caps = noop_caps();
        let req = net_req("WebFetch", "https://evil.github.com/x");
        assert!(is_deny(&engine.check(&req, &caps).await.unwrap()));
    }

    #[tokio::test]
    async fn mcp_allow_rule() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![]));
        engine.add_rule(allow_rule(PermissionScope::Mcp, "mcp__github__*"));
        let caps = noop_caps();
        let req = mcp_req("mcp__github__create_issue");
        assert_eq!(
            engine.check(&req, &caps).await.unwrap(),
            PermissionDecision::Allow
        );
    }

    #[tokio::test]
    async fn rules_snapshot_reflects_additions() {
        let engine = DefaultPermissionEngine::with_protected(ProtectedPaths::new(vec![]));
        assert_eq!(engine.rules().len(), 0);
        engine.add_rule(allow_rule(PermissionScope::Read, "src/**"));
        engine.add_rule(deny_rule(PermissionScope::Write, "/etc/**"));
        assert_eq!(engine.rules().len(), 2);
    }
}