//! 完成判定引擎测试
//!
//! 覆盖：
//! - deterministic veto（任一 deterministic fail → Fail）
//! - all pass（全部 pass → Pass，收集 evidence）
//! - inconclusive（无 check → Inconclusive）
//! - register_check（动态注册后参与判定）
//! - 非 deterministic check fail 不 veto
//! - 内置 FileExistsCheck / NoSyntaxErrorCheck 行为

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;

use alfred_core::{
    AcceptanceCheck, AccessMode, Capabilities, CheckResult, CommandSpec, ConfigSource,
    ExecutionEnv, FileSystem, FileMetadata, FsError, PermissionDecision, PermissionEngine,
    PermissionError, PermissionRequest, PermissionRule, SandboxEngine, SandboxProfile,
    SessionHandle, SessionMode, Shell, ShellKind, ShellOpts, ShellOutput, ShellError,
    VerificationEngine,
};
use alfred_proto::{
    AcceptanceSpec, Criterion, SandboxError, SessionError, SessionId, Message,
};

use alfred_verification::{
    CargoTestCheck, DefaultVerificationEngine, FileExistsCheck, NoSyntaxErrorCheck,
};

// ============================ Mock Capabilities ============================

struct MockFileSystem {
    files: RwLock<std::collections::HashMap<PathBuf, Vec<u8>>>,
}

impl MockFileSystem {
    fn new() -> Self {
        Self {
            files: RwLock::new(std::collections::HashMap::new()),
        }
    }
    fn insert(&self, path: impl Into<PathBuf>, content: impl Into<Vec<u8>>) {
        self.files.write().insert(path.into(), content.into());
    }
}

#[async_trait]
impl FileSystem for MockFileSystem {
    async fn read(&self, path: &std::path::Path) -> Result<Vec<u8>, FsError> {
        self.files
            .read()
            .get(path)
            .cloned()
            .ok_or_else(|| FsError::NotFound(path.display().to_string()))
    }
    async fn write(&self, path: &std::path::Path, data: &[u8]) -> Result<(), FsError> {
        self.files.write().insert(path.to_path_buf(), data.to_vec());
        Ok(())
    }
    async fn list(&self, _dir: &std::path::Path, _pattern: &str) -> Result<Vec<PathBuf>, FsError> {
        Ok(vec![])
    }
    async fn exists(&self, path: &std::path::Path) -> bool {
        self.files.read().contains_key(path)
    }
    async fn metadata(&self, path: &std::path::Path) -> Result<FileMetadata, FsError> {
        if self.exists(path).await {
            Ok(FileMetadata {
                size: 0,
                is_dir: false,
                is_read_only: false,
                modified: None,
            })
        } else {
            Err(FsError::NotFound(path.display().to_string()))
        }
    }
}

struct MockShell {
    exit_code: i32,
    stdout: String,
    stderr: String,
}

#[async_trait]
impl Shell for MockShell {
    async fn execute(
        &self,
        _cmd: &CommandSpec,
        _opts: &ShellOpts,
    ) -> Result<ShellOutput, ShellError> {
        Ok(ShellOutput {
            exit_code: self.exit_code,
            stdout: self.stdout.clone(),
            stderr: self.stderr.clone(),
            duration_ms: 0,
        })
    }
    fn supported_shells(&self) -> &[ShellKind] {
        &[]
    }
}

struct MockExecutionEnv {
    cwd: PathBuf,
}

impl ExecutionEnv for MockExecutionEnv {
    fn cwd(&self) -> &std::path::Path {
        &self.cwd
    }
    fn env_vars(&self) -> &std::collections::HashMap<String, String> {
        use std::collections::HashMap;
        static EMPTY: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
        EMPTY.get_or_init(HashMap::new)
    }
    fn platform(&self) -> alfred_core::Platform {
        alfred_core::Platform::Linux
    }
}

struct MockPermissionEngine;

#[async_trait]
impl PermissionEngine for MockPermissionEngine {
    async fn check(
        &self,
        _req: &PermissionRequest,
        _caps: &Capabilities,
    ) -> Result<PermissionDecision, PermissionError> {
        Ok(PermissionDecision::Allow)
    }
    fn add_rule(&self, _rule: PermissionRule) {}
    fn rules(&self) -> &[PermissionRule] {
        &[]
    }
}

struct MockSandboxEngine;

#[async_trait]
impl SandboxEngine for MockSandboxEngine {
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

struct MockConfigSource;
impl ConfigSource for MockConfigSource {
    fn get(&self, _: &str) -> Option<serde_json::Value> {
        None
    }
}

struct MockSessionHandle {
    id: SessionId,
}
#[async_trait]
impl SessionHandle for MockSessionHandle {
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
    fn injection(&self) -> &alfred_core::injection::InjectionChannels {
        unimplemented!("mock does not support injection")
    }
}

fn build_caps(fs: Arc<MockFileSystem>, shell: Arc<MockShell>) -> Capabilities {
    Capabilities::builder(
        fs,
        shell,
        Arc::new(MockExecutionEnv {
            cwd: PathBuf::from("/tmp"),
        }),
        Arc::new(MockSessionHandle {
            id: SessionId::new(),
        }),
        Arc::new(MockPermissionEngine),
        Arc::new(MockSandboxEngine),
        Arc::new(alfred_memory::InMemoryMemoryEngine::new()) as Arc<dyn alfred_core::MemoryEngine>,
        Arc::new(alfred_core::NoopPerceptionEngine),
        Arc::new(alfred_core::NoopVerificationEngine),
        Arc::new(alfred_core::EmptyMcpRegistry),
        Arc::new(alfred_memory::SimpleCompactor::default()) as Arc<dyn alfred_core::Compactor>,
        Arc::new(MockConfigSource),
        Arc::new(alfred_core::NullEventSink::new()),
    )
}

fn empty_spec() -> AcceptanceSpec {
    AcceptanceSpec {
        criteria: vec![],
        judge: None,
        verification_agent: false,
    }
}

// ============================ Test Checks ============================

struct AlwaysPassCheck {
    name: String,
    deterministic: bool,
}
#[async_trait]
impl AcceptanceCheck for AlwaysPassCheck {
    fn name(&self) -> &str {
        &self.name
    }
    fn is_deterministic(&self) -> bool {
        self.deterministic
    }
    async fn run(&self, _caps: &Capabilities) -> Result<CheckResult, alfred_proto::VerificationError> {
        Ok(CheckResult {
            passed: true,
            output: "always pass".to_string(),
            artifacts: vec![],
        })
    }
}

struct AlwaysFailCheck {
    name: String,
    deterministic: bool,
}
#[async_trait]
impl AcceptanceCheck for AlwaysFailCheck {
    fn name(&self) -> &str {
        &self.name
    }
    fn is_deterministic(&self) -> bool {
        self.deterministic
    }
    async fn run(&self, _caps: &Capabilities) -> Result<CheckResult, alfred_proto::VerificationError> {
        Ok(CheckResult {
            passed: false,
            output: "always fail".to_string(),
            artifacts: vec![],
        })
    }
}

// ============================ Tests ============================

#[tokio::test]
async fn test_inconclusive_when_no_checks() {
    let fs = Arc::new(MockFileSystem::new());
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);
    let engine = DefaultVerificationEngine::new();

    let result = engine.verify(&empty_spec(), &caps).await.unwrap();
    assert_eq!(result, alfred_proto::VerificationResult::Inconclusive);
}

#[tokio::test]
async fn test_all_pass_returns_pass_with_evidence() {
    let fs = Arc::new(MockFileSystem::new());
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    let engine = DefaultVerificationEngine::with_checks(vec![
        Box::new(AlwaysPassCheck {
            name: "pass1".to_string(),
            deterministic: true,
        }),
        Box::new(AlwaysPassCheck {
            name: "pass2".to_string(),
            deterministic: true,
        }),
    ]);

    let result = engine.verify(&empty_spec(), &caps).await.unwrap();
    match result {
        alfred_proto::VerificationResult::Pass { evidence } => {
            assert_eq!(evidence.len(), 2);
            assert_eq!(evidence[0].check_name, "pass1");
            assert_eq!(evidence[1].check_name, "pass2");
            assert!(evidence.iter().all(|e| e.passed));
        }
        other => panic!("expected Pass, got {:?}", other),
    }
}

#[tokio::test]
async fn test_deterministic_veto() {
    let fs = Arc::new(MockFileSystem::new());
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    // 一个 pass + 一个 deterministic fail → 整体 Fail
    let engine = DefaultVerificationEngine::with_checks(vec![
        Box::new(AlwaysPassCheck {
            name: "pass1".to_string(),
            deterministic: true,
        }),
        Box::new(AlwaysFailCheck {
            name: "fail_det".to_string(),
            deterministic: true,
        }),
    ]);

    let result = engine.verify(&empty_spec(), &caps).await.unwrap();
    match result {
        alfred_proto::VerificationResult::Fail { evidence, reason } => {
            assert!(reason.contains("fail_det"), "reason should mention check: {}", reason);
            assert_eq!(evidence.len(), 2);
            // evidence 中应包含 fail 记录
            assert!(evidence.iter().any(|e| !e.passed && e.check_name == "fail_det"));
        }
        other => panic!("expected Fail, got {:?}", other),
    }
}

#[tokio::test]
async fn test_non_deterministic_fail_does_not_veto() {
    let fs = Arc::new(MockFileSystem::new());
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    // deterministic pass + 非 deterministic fail → 仍 Pass（advisory fail 记录但不 veto）
    let engine = DefaultVerificationEngine::with_checks(vec![
        Box::new(AlwaysPassCheck {
            name: "pass_det".to_string(),
            deterministic: true,
        }),
        Box::new(AlwaysFailCheck {
            name: "fail_advisory".to_string(),
            deterministic: false,
        }),
    ]);

    let result = engine.verify(&empty_spec(), &caps).await.unwrap();
    match result {
        alfred_proto::VerificationResult::Pass { evidence } => {
            assert_eq!(evidence.len(), 2);
            // advisory fail 仍记录在 evidence 中
            let advisory = evidence.iter().find(|e| e.check_name == "fail_advisory").unwrap();
            assert!(!advisory.passed);
        }
        other => panic!("expected Pass (advisory fail should not veto), got {:?}", other),
    }
}

#[tokio::test]
async fn test_register_check_participates_in_verify() {
    let fs = Arc::new(MockFileSystem::new());
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    let engine = DefaultVerificationEngine::new();
    // 初始无 check → Inconclusive
    assert_eq!(engine.check_count(), 0);
    let r0 = engine.verify(&empty_spec(), &caps).await.unwrap();
    assert_eq!(r0, alfred_proto::VerificationResult::Inconclusive);

    // 注册一个 pass check → Pass
    engine.register_check(Box::new(AlwaysPassCheck {
        name: "registered".to_string(),
        deterministic: true,
    }));
    assert_eq!(engine.check_count(), 1);

    let r1 = engine.verify(&empty_spec(), &caps).await.unwrap();
    match r1 {
        alfred_proto::VerificationResult::Pass { evidence } => {
            assert_eq!(evidence.len(), 1);
            assert_eq!(evidence[0].check_name, "registered");
        }
        other => panic!("expected Pass after register, got {:?}", other),
    }

    // 再注册一个 deterministic fail → Fail
    engine.register_check(Box::new(AlwaysFailCheck {
        name: "registered_fail".to_string(),
        deterministic: true,
    }));
    assert_eq!(engine.check_count(), 2);

    let r2 = engine.verify(&empty_spec(), &caps).await.unwrap();
    assert!(matches!(r2, alfred_proto::VerificationResult::Fail { .. }));
}

#[tokio::test]
async fn test_file_exists_check_pass_and_fail() {
    let fs = Arc::new(MockFileSystem::new());
    fs.insert("/tmp/exists.txt", b"hello");
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    // 存在 → pass
    let pass_check = FileExistsCheck::new("/tmp/exists.txt");
    let r = pass_check.run(&caps).await.unwrap();
    assert!(r.passed);
    assert_eq!(r.artifacts.len(), 1);

    // 不存在 → fail
    let fail_check = FileExistsCheck::new("/tmp/missing.txt");
    let r = fail_check.run(&caps).await.unwrap();
    assert!(!r.passed);
    assert!(r.artifacts.is_empty());
}

#[tokio::test]
async fn test_file_exists_check_veto_in_engine() {
    let fs = Arc::new(MockFileSystem::new());
    fs.insert("/tmp/exists.txt", b"hello");
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    let engine = DefaultVerificationEngine::with_checks(vec![
        Box::new(FileExistsCheck::new("/tmp/missing.txt")),
    ]);
    let result = engine.verify(&empty_spec(), &caps).await.unwrap();
    assert!(matches!(
        result,
        alfred_proto::VerificationResult::Fail { .. }
    ));
}

#[tokio::test]
async fn test_cargo_test_check_pass() {
    let fs = Arc::new(MockFileSystem::new());
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: "running 3 tests\n... 3 passed".to_string(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    let check = CargoTestCheck::new();
    let r = check.run(&caps).await.unwrap();
    assert!(r.passed);
    assert!(r.output.contains("3 passed"));
}

#[tokio::test]
async fn test_cargo_test_check_fail_veto() {
    let fs = Arc::new(MockFileSystem::new());
    let shell = Arc::new(MockShell {
        exit_code: 101,
        stdout: String::new(),
        stderr: "test failed".to_string(),
    });
    let caps = build_caps(fs, shell);

    let engine = DefaultVerificationEngine::with_checks(vec![Box::new(CargoTestCheck::new())]);
    let result = engine.verify(&empty_spec(), &caps).await.unwrap();
    assert!(matches!(
        result,
        alfred_proto::VerificationResult::Fail { .. }
    ));
}

#[tokio::test]
async fn test_no_syntax_error_check_clean_file() {
    let fs = Arc::new(MockFileSystem::new());
    fs.insert(
        "/tmp/clean.rs",
        b"fn main() {\n    let x = vec![1, 2, 3];\n    println!(\"{}\", x.len());\n}\n",
    );
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    let check = NoSyntaxErrorCheck::new("/tmp/clean.rs");
    let r = check.run(&caps).await.unwrap();
    assert!(r.passed, "expected pass for clean file: {}", r.output);
}

#[tokio::test]
async fn test_no_syntax_error_check_unbalanced() {
    let fs = Arc::new(MockFileSystem::new());
    fs.insert("/tmp/bad.rs", b"fn main() {\n    let x = vec![1, 2, 3;\n}\n");
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    let check = NoSyntaxErrorCheck::new("/tmp/bad.rs");
    let r = check.run(&caps).await.unwrap();
    assert!(!r.passed, "expected fail for unbalanced brackets: {}", r.output);
}

#[tokio::test]
async fn test_spec_with_criteria_still_uses_registered_checks() {
    // spec.criteria 仅是声明；判定仍依赖 registered checks。
    let fs = Arc::new(MockFileSystem::new());
    let shell = Arc::new(MockShell {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    });
    let caps = build_caps(fs, shell);

    let spec = AcceptanceSpec {
        criteria: vec![Criterion {
            description: "tests pass".to_string(),
            check_name: "cargo_test".to_string(),
            required: true,
        }],
        judge: None,
        verification_agent: false,
    };

    let engine = DefaultVerificationEngine::new();
    // 有 criteria 但无 registered check → Inconclusive
    let r = engine.verify(&spec, &caps).await.unwrap();
    assert_eq!(r, alfred_proto::VerificationResult::Inconclusive);

    // 注册对应 check 后 → Pass
    engine.register_check(Box::new(AlwaysPassCheck {
        name: "cargo_test".to_string(),
        deterministic: true,
    }));
    let r = engine.verify(&spec, &caps).await.unwrap();
    assert!(matches!(r, alfred_proto::VerificationResult::Pass { .. }));
}