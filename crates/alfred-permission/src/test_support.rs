//! 测试辅助：mock Capabilities + 规则/请求构造器
//!
//! 仅在 `cfg(test)` 下编译。提供最小化的 mock trait 实现，用于构建
//! `Capabilities`（`DefaultPermissionEngine::check` 实际不读取 caps 字段，
//! 但 trait 签名要求传入）。

#![cfg(test)]

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use alfred_core::{
    AccessMode, Capabilities, CommandSpec, ConfigSource, ExecutionEnv, FileSystem, FileMetadata,
    FsError, InjectionChannels, Platform, QueueMode, SandboxEngine, SandboxProfile,
    SessionHandle, SessionId, SessionMode, SessionError, Shell, ShellError, ShellKind, ShellOpts,
    ShellOutput, SteerPropagation,
};
use alfred_proto::{
    Message, PermissionDecision, PermissionRequest, PermissionRule, PermissionScope, SandboxError,
};

// ── Mock trait 实现 ──────────────────────────────────────────────────────

struct NoopFs;
#[async_trait]
impl FileSystem for NoopFs {
    async fn read(&self, _: &std::path::Path) -> Result<Vec<u8>, FsError> {
        Ok(vec![])
    }
    async fn write(&self, _: &std::path::Path, _: &[u8]) -> Result<(), FsError> {
        Ok(())
    }
    async fn list(
        &self,
        _: &std::path::Path,
        _: &str,
    ) -> Result<Vec<std::path::PathBuf>, FsError> {
        Ok(vec![])
    }
    async fn exists(&self, _: &std::path::Path) -> bool {
        false
    }
    async fn metadata(&self, _: &std::path::Path) -> Result<FileMetadata, FsError> {
        Err(FsError::NotFound("noop".to_string()))
    }
}

struct NoopShell;
#[async_trait]
impl Shell for NoopShell {
    async fn execute(
        &self,
        _: &CommandSpec,
        _: &ShellOpts,
    ) -> Result<ShellOutput, ShellError> {
        Ok(ShellOutput {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: 0,
        })
    }
    fn supported_shells(&self) -> &[ShellKind] {
        &[]
    }
}

struct NoopExecEnv;
impl ExecutionEnv for NoopExecEnv {
    fn cwd(&self) -> &std::path::Path {
        std::path::Path::new("/tmp")
    }
    fn env_vars(&self) -> &HashMap<String, String> {
        static EMPTY: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
        EMPTY.get_or_init(HashMap::new)
    }
    fn platform(&self) -> Platform {
        Platform::Linux
    }
}

struct NoopConfig;
impl ConfigSource for NoopConfig {
    fn get(&self, _: &str) -> Option<serde_json::Value> {
        None
    }
}

struct NoopSandbox;
#[async_trait]
impl SandboxEngine for NoopSandbox {
    async fn validate_path(&self, _: &std::path::Path, _: AccessMode) -> Result<(), SandboxError> {
        Ok(())
    }
    async fn validate_command(&self, _: &CommandSpec) -> Result<(), SandboxError> {
        Ok(())
    }
    async fn validate_network(&self, _: &str) -> Result<(), SandboxError> {
        Ok(())
    }
    fn platform_profile(&self) -> SandboxProfile {
        SandboxProfile::None
    }
}

struct NoopSession {
    id: SessionId,
    injection: InjectionChannels,
}
#[async_trait]
impl SessionHandle for NoopSession {
    fn id(&self) -> &SessionId {
        &self.id
    }
    async fn append_message(&self, _msg: Message) -> Result<usize, SessionError> {
        Ok(0)
    }
    async fn active_messages(&self) -> Result<Vec<Message>, SessionError> {
        Ok(vec![])
    }
    async fn estimate_tokens(&self) -> Result<u32, SessionError> {
        Ok(0)
    }
    fn mode(&self) -> SessionMode {
        SessionMode::Normal
    }
    async fn set_mode(&self, _mode: SessionMode) {}
    fn injection(&self) -> &InjectionChannels {
        &self.injection
    }
}

// ── 构造器 ────────────────────────────────────────────────────────────────

/// 构建一个最小化的 `Capabilities`（所有字段填充 noop 实现）。
pub fn noop_caps() -> Capabilities {
    let (steer_tx, steer_rx) = tokio::sync::mpsc::channel(1);
    let (follow_up_tx, follow_up_rx) = tokio::sync::mpsc::channel(1);
    let (next_turn_tx, next_turn_rx) = tokio::sync::mpsc::channel(1);
    // 保留 sender 防止通道关闭（测试不使用）
    std::mem::forget(steer_tx);
    std::mem::forget(follow_up_tx);
    std::mem::forget(next_turn_tx);

    let injection = InjectionChannels {
        steer: steer_rx,
        interrupt: CancellationToken::new(),
        follow_up: follow_up_rx,
        next_turn: next_turn_rx,
        mode: QueueMode::All,
        steer_propagation: SteerPropagation::None,
    };

    let session = Arc::new(NoopSession {
        id: SessionId::nil(),
        injection,
    });

    Capabilities::builder(
        Arc::new(NoopFs),
        Arc::new(NoopShell),
        Arc::new(NoopExecEnv),
        session,
        Arc::new(NoopPermissionEngine),
        Arc::new(NoopSandbox),
        Arc::new(alfred_memory::InMemoryMemoryEngine::new()) as Arc<dyn alfred_core::MemoryEngine>,
        Arc::new(alfred_core::NoopPerceptionEngine),
        Arc::new(alfred_core::NoopVerificationEngine),
        Arc::new(alfred_core::EmptyMcpRegistry),
        Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
        Arc::new(NoopConfig),
        Arc::new(alfred_core::NullEventSink::new()),
    )
}

/// 占位 PermissionEngine（caps 内部用，测试目标引擎在外部调用）
struct NoopPermissionEngine;
#[async_trait]
impl alfred_core::PermissionEngine for NoopPermissionEngine {
    async fn check(
        &self,
        _req: &PermissionRequest,
        _caps: &Capabilities,
    ) -> Result<PermissionDecision, alfred_proto::PermissionError> {
        Ok(PermissionDecision::Allow)
    }
    fn add_rule(&self, _rule: PermissionRule) {}
    fn rules(&self) -> &[PermissionRule] {
        &[]
    }
}

// ── 规则/请求构造器 ───────────────────────────────────────────────────────

pub fn allow_rule(scope: PermissionScope, pattern: &str) -> PermissionRule {
    PermissionRule {
        scope,
        pattern: pattern.to_string(),
        decision: PermissionDecision::Allow,
        source: "test".to_string(),
    }
}

pub fn deny_rule(scope: PermissionScope, pattern: &str) -> PermissionRule {
    PermissionRule {
        scope,
        pattern: pattern.to_string(),
        decision: PermissionDecision::Deny {
            reason: "test deny".to_string(),
        },
        source: "test".to_string(),
    }
}

pub fn read_req(tool: &str, target: &str) -> PermissionRequest {
    PermissionRequest {
        tool_name: tool.to_string(),
        scope: PermissionScope::Read,
        target: target.to_string(),
        input: serde_json::Value::Null,
    }
}

pub fn write_req(tool: &str, target: &str) -> PermissionRequest {
    PermissionRequest {
        tool_name: tool.to_string(),
        scope: PermissionScope::Write,
        target: target.to_string(),
        input: serde_json::Value::Null,
    }
}

pub fn exec_req(tool: &str, target: &str) -> PermissionRequest {
    PermissionRequest {
        tool_name: tool.to_string(),
        scope: PermissionScope::Exec,
        target: target.to_string(),
        input: serde_json::Value::Null,
    }
}

pub fn net_req(tool: &str, target: &str) -> PermissionRequest {
    PermissionRequest {
        tool_name: tool.to_string(),
        scope: PermissionScope::Net,
        target: target.to_string(),
        input: serde_json::Value::Null,
    }
}

pub fn mcp_req(target: &str) -> PermissionRequest {
    PermissionRequest {
        tool_name: target.to_string(),
        scope: PermissionScope::Mcp,
        target: target.to_string(),
        input: serde_json::Value::Null,
    }
}

pub fn is_deny(d: &PermissionDecision) -> bool {
    matches!(d, PermissionDecision::Deny { .. })
}