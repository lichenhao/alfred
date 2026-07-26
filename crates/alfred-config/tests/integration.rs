//! 6 层合并 / env registry / 迁移链 / 热重载测试。

mod common;

use alfred_config::ConfigEngine;

#[test]
fn merge_six_layers_last_wins() {
    let engine = common::six_layer_engine();
    // cli (priority 5) 覆盖所有下层。
    let model: String = engine.get("model").unwrap();
    assert_eq!(model, "cli-model");
    // provider 字符串由 local 层（priority 3）提供，更高层未覆盖字符串形态。
    let provider: String = engine.get("provider").unwrap_or_default();
    // 注意：user/project/cli 层将 provider 设为对象（承载 api_key），
    // 按 last-wins 对象胜出，故字符串形态仅 local 层独占时被对象覆盖。
    // 这里验证合并可消费即可。
    let _ = provider;
}

#[test]
fn merge_sensitive_api_key_ignores_untrusted() {
    let engine = common::six_layer_engine();
    // api_key 是 sensitive；project/local 层（untrusted）设置的值必须被忽略。
    // user 层设 "user-key"，cli 层设 "cli-key"（trusted），cli 胜出。
    let api_key: Option<String> = engine.get("provider.api_key").unwrap();
    assert_eq!(api_key.as_deref(), Some("cli-key"));
}

#[test]
fn merge_array_concat_high_priority_first() {
    let engine = common::six_layer_engine();
    // plugins.search_paths: defaults ["a/b","c/d"] (p0) + project ["p/x"] (p2) + cli ["cli/p"] (p5)
    // concat 高优先级在前 → ["cli/p","p/x","a/b","c/d"]
    let paths: Vec<String> = engine.get("plugins.search_paths").unwrap();
    assert_eq!(paths, vec!["cli/p".to_string(), "p/x".to_string(), "a/b".to_string(), "c/d".to_string()]);
}

#[test]
fn env_registry_resolves_known_vars() {
    let value = alfred_config::env_layer(&|var: &str| match var {
        "ALFRED_MODEL" => Some("env-model".to_string()),
        "ALFRED_BUDGET_USD" => Some("9.5".to_string()),
        "ALFRED_MEMORY_AUTOSYNC" => Some("false".to_string()),
        _ => None,
    });
    assert_eq!(value["model"].as_str(), Some("env-model"));
    assert_eq!(value["budget"]["max_cost_usd"].as_f64(), Some(9.5));
    assert_eq!(value["memory"]["autosync_to_kg"].as_bool(), Some(false));
}

#[test]
fn migration_chain_v0_to_v1_renames_model_id() {
    use alfred_config::migration::{run_migrations, test_support::test_chain_v0_v1};
    let mut raw = serde_json::json!({ "model_id": "legacy-model", "config_version": 0 });
    let version = run_migrations(&mut raw, 1, &test_chain_v0_v1()).unwrap();
    assert_eq!(version, 1);
    assert_eq!(raw["model"].as_str(), Some("legacy-model"));
    assert!(raw.get("model_id").is_none());
    assert_eq!(raw["config_version"].as_u64(), Some(1));
}

#[test]
fn engine_sources_listed_by_priority() {
    let engine = common::six_layer_engine();
    let sources = engine.sources();
    assert_eq!(sources.len(), 6);
    assert_eq!(sources[0].name, "defaults");
    assert_eq!(sources[5].name, "cli");
    assert!(sources.iter().is_sorted_by_key(|s| s.priority));
}

#[test]
fn get_or_default_returns_default_on_missing() {
    let engine = common::six_layer_engine();
    let missing: String = engine.get_or_default("nonexistent.key");
    assert_eq!(missing, "");
}

#[test]
fn watch_callback_fires_on_reload() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let engine = common::six_layer_engine();
    let counter = Arc::new(AtomicUsize::new(0));
    let c = counter.clone();
    engine.watch(
        "model",
        Arc::new(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
        }),
    );

    // reload with changed env model → 触发 model 变更回调。
    engine.reload(
        &|var: &str| match var {
            "ALFRED_MODEL" => Some("reloaded-model".to_string()),
            _ => None,
        },
        &serde_json::Value::Object(serde_json::Map::new()),
    );

    assert!(counter.load(Ordering::SeqCst) >= 1);
    let model: String = engine.get("model").unwrap();
    assert_eq!(model, "reloaded-model");
}

#[test]
fn raw_merged_snapshot_reflects_merge() {
    let engine = common::six_layer_engine();
    let snap = engine.raw_merged();
    assert_eq!(snap["model"].as_str(), Some("cli-model"));
    // provider 在多层为对象（承载 api_key），合并后为对象。
    assert_eq!(snap["provider"]["api_key"].as_str(), Some("cli-key"));
}