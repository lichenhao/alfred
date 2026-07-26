//! 测试公共夹具：构造 6 层 source 的 engine（无文件 IO）。

use alfred_config::{ConfigSource, DefaultConfigEngine, SourceLayer};

pub fn six_layer_engine() -> DefaultConfigEngine {
    // defaults (priority 0)
    let defaults = serde_json::json!({
        "model": "defaults-model",
        "provider": "anthropic",
        "plugins": { "search_paths": ["a/b", "c/d"] },
    });

    // user (priority 1, trusted)
    let user = serde_json::json!({
        "model": "user-model",
        "provider": { "api_key": "user-key" },
    });

    // project (priority 2, untrusted) — api_key 必须被忽略
    let project = serde_json::json!({
        "model": "project-model",
        "provider": { "api_key": "project-key-leak" },
        "plugins": { "search_paths": ["p/x"] },
    });

    // local (priority 3, untrusted)
    let local = serde_json::json!({
        "model": "local-model",
        "provider": "anthropic",
    });

    // env (priority 4, trusted)
    let env = serde_json::json!({
        "model": "env-model",
    });

    // cli (priority 5, trusted)
    let cli = serde_json::json!({
        "model": "cli-model",
        "provider": { "api_key": "cli-key" },
        "plugins": { "search_paths": ["cli/p"] },
    });

    let layers = vec![
        SourceLayer::new(ConfigSource::new("defaults", 0, None, true), defaults),
        SourceLayer::new(ConfigSource::new("user", 1, None, true), user),
        SourceLayer::new(ConfigSource::new("project", 2, None, false), project),
        SourceLayer::new(ConfigSource::new("local", 3, None, false), local),
        SourceLayer::new(ConfigSource::new("env", 4, None, true), env),
        SourceLayer::new(ConfigSource::new("cli", 5, None, true), cli),
    ];

    DefaultConfigEngine::from_layers(layers)
}