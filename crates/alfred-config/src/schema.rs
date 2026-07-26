//! AlfredConfig + 子配置 struct（对应 ARCHITECTURE.md §5.5）。
//!
//! 由于本 crate 不引入 proc-macro，`#[config(...)]` 标注通过 [`FieldMeta`]
//! 表（见 [`SCHEMA`]/[`FIELD_META`]）显式声明，合并层据此判断
//! sensitive / merge 语义。

use std::collections::HashMap;

use alfred_proto::RouterConfig;
use serde::{Deserialize, Serialize};

// ───────────────────────── 顶层 ─────────────────────────

/// alfred 统一配置根（ARCHITECTURE §5.5）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AlfredConfig {
    /// 配置版本号（迁移链依据，ARCHITECTURE §5.7）。
    #[serde(default)]
    pub config_version: u32,

    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_provider")]
    pub provider: String,
    /// `provider.api_key`，sensitive。
    #[serde(default)]
    pub api_key: Option<String>,

    #[serde(default = "default_router")]
    pub model_routing: RouterConfig,

    /// sensitive + deny_first。
    #[serde(default)]
    pub permissions: PermissionConfig,

    /// sensitive。
    #[serde(default)]
    pub sandbox: SandboxConfig,

    #[serde(default)]
    pub memory: MemoryConfig,
    #[serde(default)]
    pub compact: CompactConfig,
    #[serde(default)]
    pub budget: BudgetConfig,
    #[serde(default)]
    pub prompt: PromptConfig,
    #[serde(default)]
    pub net: NetSchedulerConfig,
    #[serde(default)]
    pub plugins: PluginsConfig,
    #[serde(default)]
    pub log: LogConfig,
}

fn default_router() -> RouterConfig {
    use alfred_proto::{ComplexityAssessor, ComplexityRouting, SubagentModelPolicy};
    RouterConfig {
        default_model: default_model(),
        fallback_model: None,
        task_routing: std::collections::HashMap::new(),
        complexity_routing: ComplexityRouting {
            enabled: false,
            assessor: ComplexityAssessor::Heuristic,
            rules: Vec::new(),
        },
        subagent_model: SubagentModelPolicy::Inherit,
    }
}

impl Default for AlfredConfig {
    fn default() -> Self {
        Self {
            config_version: 1,
            model: default_model(),
            provider: default_provider(),
            api_key: None,
            model_routing: default_router(),
            permissions: PermissionConfig::default(),
            sandbox: SandboxConfig::default(),
            memory: MemoryConfig::default(),
            compact: CompactConfig::default(),
            budget: BudgetConfig::default(),
            prompt: PromptConfig::default(),
            net: NetSchedulerConfig::default(),
            plugins: PluginsConfig::default(),
            log: LogConfig::default(),
        }
    }
}

fn default_model() -> String {
    "claude-sonnet-4".to_string()
}
fn default_provider() -> String {
    "anthropic".to_string()
}

impl AlfredConfig {
    /// 编译期默认值（priority 0）。
    pub fn defaults() -> serde_json::Value {
        serde_json::to_value(Self::default())
            .expect("AlfredConfig defaults serialize")
    }
}

// ───────────────────────── Budget ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BudgetConfig {
    #[serde(default)]
    pub max_cost_usd: Option<f64>,
    #[serde(default = "default_max_iterations")]
    pub max_iterations: u32,
    #[serde(default = "default_max_tokens_per_turn")]
    pub max_tokens_per_turn: u32,
    #[serde(default = "default_context_window")]
    pub context_window: u32,
}

fn default_max_iterations() -> u32 {
    50
}
fn default_max_tokens_per_turn() -> u32 {
    16384
}
fn default_context_window() -> u32 {
    200000
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            max_cost_usd: None,
            max_iterations: default_max_iterations(),
            max_tokens_per_turn: default_max_tokens_per_turn(),
            context_window: default_context_window(),
        }
    }
}

// ───────────────────────── Compact ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompactConfig {
    #[serde(default = "default_auto_threshold_offset")]
    pub auto_threshold_offset: u32,
    #[serde(default = "default_warn_threshold_offset")]
    pub warn_threshold_offset: u32,
    #[serde(default = "default_block_threshold_offset")]
    pub block_threshold_offset: u32,
    #[serde(default = "default_max_tool_result_bytes")]
    pub max_tool_result_bytes: u32,
}

fn default_auto_threshold_offset() -> u32 {
    13000
}
fn default_warn_threshold_offset() -> u32 {
    20000
}
fn default_block_threshold_offset() -> u32 {
    3000
}
fn default_max_tool_result_bytes() -> u32 {
    8192
}

impl Default for CompactConfig {
    fn default() -> Self {
        Self {
            auto_threshold_offset: default_auto_threshold_offset(),
            warn_threshold_offset: default_warn_threshold_offset(),
            block_threshold_offset: default_block_threshold_offset(),
            max_tool_result_bytes: default_max_tool_result_bytes(),
        }
    }
}

// ───────────────────────── Memory ─────────────────────────

/// KG 后端选择（ARCHITECTURE §5.5 MemoryConfig.kg_backend）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum KgBackend {
    Sqlite,
    SqliteWithVector,
}

impl Default for KgBackend {
    fn default() -> Self {
        Self::Sqlite
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryConfig {
    #[serde(default)]
    pub kg_backend: KgBackend,
    #[serde(default = "default_true")]
    pub autosync_to_kg: bool,
    #[serde(default = "default_consolidator_interval")]
    pub consolidator_interval_hours: u32,
    #[serde(default = "default_consolidator_min_sessions")]
    pub consolidator_min_sessions: u32,
}

fn default_true() -> bool {
    true
}
fn default_consolidator_interval() -> u32 {
    24
}
fn default_consolidator_min_sessions() -> u32 {
    5
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            kg_backend: KgBackend::default(),
            autosync_to_kg: default_true(),
            consolidator_interval_hours: default_consolidator_interval(),
            consolidator_min_sessions: default_consolidator_min_sessions(),
        }
    }
}

// ───────────────────────── Permission ─────────────────────────

/// 权限配置（sensitive + deny_first，ARCHITECTURE §5.5 / §6.6）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PermissionConfig {
    #[serde(default)]
    pub allow: PermissionRules,
    #[serde(default)]
    pub deny: PermissionRules,
    #[serde(default)]
    pub protected_paths: ProtectedPaths,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PermissionRules {
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub write: Vec<String>,
    #[serde(default)]
    pub exec: Vec<String>,
    #[serde(default)]
    pub net: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProtectedPaths {
    #[serde(default)]
    pub always_ask: Vec<String>,
}

// ───────────────────────── Sandbox ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SandboxConfig {
    #[serde(default = "default_sandbox_profile")]
    pub profile: String,
    #[serde(default)]
    pub file: SandboxFileConfig,
    #[serde(default)]
    pub command: SandboxCommandConfig,
    #[serde(default)]
    pub net: SandboxNetConfig,
}

fn default_sandbox_profile() -> String {
    "standard".to_string()
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            profile: default_sandbox_profile(),
            file: SandboxFileConfig::default(),
            command: SandboxCommandConfig::default(),
            net: SandboxNetConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SandboxFileConfig {
    #[serde(default)]
    pub deny_write_patterns: Vec<String>,
    #[serde(default)]
    pub allow_read_patterns: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SandboxCommandConfig {
    #[serde(default)]
    pub dangerous_patterns: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SandboxNetConfig {
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub denied_domains: Vec<String>,
}

// ───────────────────────── Prompt ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PromptConfig {
    #[serde(default = "default_output_style")]
    pub output_style: String,
    #[serde(default)]
    pub override_: PromptOverride,
}

fn default_output_style() -> String {
    "concise".to_string()
}

impl Default for PromptConfig {
    fn default() -> Self {
        Self {
            output_style: default_output_style(),
            override_: PromptOverride::default(),
        }
    }
}

/// Prompt 覆盖（ALFRED_PROMPT_OVERRIDE_<section>=base64）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PromptOverride {
    #[serde(default)]
    pub intro: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
}

// ───────────────────────── Net ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NetSchedulerConfig {
    #[serde(default = "default_net_max_concurrent")]
    pub max_concurrent: u32,
    #[serde(default = "default_net_max_per_host")]
    pub max_per_host: u32,
    #[serde(default = "default_net_max_rps")]
    pub max_rps: u32,
    #[serde(default = "default_net_timeout")]
    pub default_timeout_secs: u32,
    #[serde(default)]
    pub backoff: NetBackoff,
    #[serde(default)]
    pub circuit_breaker: NetCircuitBreaker,
}

fn default_net_max_concurrent() -> u32 {
    64
}
fn default_net_max_per_host() -> u32 {
    8
}
fn default_net_max_rps() -> u32 {
    100
}
fn default_net_timeout() -> u32 {
    30
}

impl Default for NetSchedulerConfig {
    fn default() -> Self {
        Self {
            max_concurrent: default_net_max_concurrent(),
            max_per_host: default_net_max_per_host(),
            max_rps: default_net_max_rps(),
            default_timeout_secs: default_net_timeout(),
            backoff: NetBackoff::default(),
            circuit_breaker: NetCircuitBreaker::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NetBackoff {
    #[serde(default = "default_backoff_base")]
    pub base_ms: u32,
    #[serde(default = "default_backoff_max")]
    pub max_ms: u32,
    #[serde(default = "default_true")]
    pub retry_after_header: bool,
    #[serde(default = "default_backoff_retries")]
    pub max_retries: u32,
}

fn default_backoff_base() -> u32 {
    500
}
fn default_backoff_max() -> u32 {
    32000
}
fn default_backoff_retries() -> u32 {
    3
}

impl Default for NetBackoff {
    fn default() -> Self {
        Self {
            base_ms: default_backoff_base(),
            max_ms: default_backoff_max(),
            retry_after_header: default_true(),
            max_retries: default_backoff_retries(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NetCircuitBreaker {
    #[serde(default = "default_cb_failure")]
    pub failure_threshold: u32,
    #[serde(default = "default_cb_cooldown")]
    pub cooldown_secs: u32,
}

fn default_cb_failure() -> u32 {
    5
}
fn default_cb_cooldown() -> u32 {
    60
}

impl Default for NetCircuitBreaker {
    fn default() -> Self {
        Self {
            failure_threshold: default_cb_failure(),
            cooldown_secs: default_cb_cooldown(),
        }
    }
}

// ───────────────────────── Plugins ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginsConfig {
    #[serde(default = "default_plugin_paths")]
    pub search_paths: Vec<String>,
    #[serde(default = "default_true")]
    pub hot_reload: bool,
}

fn default_plugin_paths() -> Vec<String> {
    vec!["~/.alfred/plugins".to_string(), "./.alfred/plugins".to_string()]
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            search_paths: default_plugin_paths(),
            hot_reload: default_true(),
        }
    }
}

// ───────────────────────── Log ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LogConfig {
    #[serde(default = "default_log_level")]
    pub level: String,
}

fn default_log_level() -> String {
    "info".to_string()
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
        }
    }
}

// ───────────────────────── Schema 元信息 ─────────────────────────

/// 字段合并语义（ARCHITECTURE §5.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeStrategy {
    /// 普通字段：高优先级覆盖低优先级。
    LastWins,
    /// 安全敏感字段：只从 trusted=true 来源取，deny 优先。
    Sensitive,
    /// deny_first：任一层 deny 即 deny（用于 permissions）。
    DenyFirst,
    /// 数组字段：按优先级拼接，高优先级在前。
    ArrayConcat,
}

/// 单个配置字段的元信息（等价于 `#[config(...)]` 标注）。
#[derive(Debug, Clone, Copy)]
pub struct FieldMeta {
    pub key: &'static str,
    pub sensitive: bool,
    pub merge: MergeStrategy,
}

/// 全量字段元信息表（合并层据此决定语义）。
///
/// 未列入此表的字段按 [`MergeStrategy::LastWins`] 处理。
pub static FIELD_META: &[FieldMeta] = &[
    FieldMeta { key: "provider.api_key", sensitive: true, merge: MergeStrategy::Sensitive },
    FieldMeta { key: "permissions", sensitive: true, merge: MergeStrategy::DenyFirst },
    FieldMeta { key: "sandbox", sensitive: true, merge: MergeStrategy::Sensitive },
    FieldMeta { key: "permissions.allow.read", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "permissions.allow.write", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "permissions.allow.exec", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "permissions.allow.net", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "permissions.deny.read", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "permissions.deny.write", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "permissions.deny.exec", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "permissions.deny.net", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "permissions.protected_paths.always_ask", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "sandbox.file.deny_write_patterns", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "sandbox.file.allow_read_patterns", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "sandbox.command.dangerous_patterns", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "sandbox.net.allowed_domains", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "sandbox.net.denied_domains", sensitive: true, merge: MergeStrategy::ArrayConcat },
    FieldMeta { key: "plugins.search_paths", sensitive: false, merge: MergeStrategy::ArrayConcat },
];

/// 查询某 key 的字段元信息；未声明返回默认 [`MergeStrategy::LastWins`]。
pub fn field_meta(key: &str) -> (bool, MergeStrategy) {
    for m in FIELD_META {
        if m.key == key {
            return (m.sensitive, m.merge);
        }
    }
    (false, MergeStrategy::LastWins)
}

/// 判断 key 是否落在 sensitive 子树（任一声明 key 的前缀匹配）。
pub fn is_sensitive_subtree(key: &str) -> bool {
    for m in FIELD_META {
        if m.sensitive && (m.key == key || m.key.starts_with(&format!("{key}.")) || key.starts_with(&format!("{}.", m.key))) {
            return true;
        }
    }
    false
}

/// 顶层默认值（priority 0 source）。
pub fn defaults_value() -> serde_json::Value {
    AlfredConfig::defaults()
}

/// 用于 HashMap 字段（如 task_routing）的空默认占位，避免序列化 panic。
pub fn empty_task_routing() -> HashMap<String, String> {
    HashMap::new()
}