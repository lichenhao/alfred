//! 版本化迁移（ARCHITECTURE §5.7）。

use crate::error::ConfigError;

/// 单条迁移规则：把 `from_version` 的 raw 配置升级到 `from_version + 1`。
pub trait ConfigMigration: Send + Sync {
    /// 源版本号（迁移前）。
    fn from_version(&self) -> u32;
    /// 就地迁移 raw JSON 配置。
    fn migrate(&self, raw: &mut serde_json::Value) -> Result<(), ConfigError>;
}

/// 内置迁移链：按 `from_version` 升序执行。
///
/// 当前 schema 默认版本为 1，迁移链为空占位；新增 breaking change 时在此追加。
pub fn builtin_migrations() -> Vec<Box<dyn ConfigMigration>> {
    vec![]
}

/// 读取 raw 配置的 `config_version`（缺失视为 0）。
pub fn current_version(raw: &serde_json::Value) -> u32 {
    raw.get("config_version")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
        .unwrap_or(0)
}

/// 按序运行迁移链，将 raw 升级到目标版本。
///
/// 仅执行 `from_version >= current` 且 `from_version < target` 的迁移。
pub fn run_migrations(
    raw: &mut serde_json::Value,
    target: u32,
    chain: &[Box<dyn ConfigMigration>],
) -> Result<u32, ConfigError> {
    let mut version = current_version(raw);
    for m in chain {
        let from = m.from_version();
        if from >= version && from < target {
            m.migrate(raw)?;
            version = from + 1;
            raw["config_version"] = serde_json::Value::Number(version.into());
        }
    }
    // 若未声明任何迁移但版本低于 target，直接抬升版本号。
    if version < target {
        version = target;
        raw["config_version"] = serde_json::Value::Number(version.into());
    }
    Ok(version)
}

// ─── 示例迁移（仅供测试引用，不进 builtin 链） ───

/// v0 → v1：把旧字段 `model_id` 重命名为 `model`。
pub struct MigrateV0ToV1;

impl ConfigMigration for MigrateV0ToV1 {
    fn from_version(&self) -> u32 {
        0
    }
    fn migrate(&self, raw: &mut serde_json::Value) -> Result<(), ConfigError> {
        if let Some(obj) = raw.as_object_mut() {
            if let Some(model_id) = obj.remove("model_id") {
                obj.entry("model").or_insert(model_id);
            }
        }
        Ok(())
    }
}

/// 测试用迁移链辅助（公开供集成测试引用）。
pub mod test_support {
    use super::*;

    /// 测试用迁移链：仅含 v0→v1。
    pub fn test_chain_v0_v1() -> Vec<Box<dyn ConfigMigration>> {
        vec![Box::new(MigrateV0ToV1)]
    }
}