//! 统一环境变量注册表（ARCHITECTURE §5.6）+ env 层解析。

use std::collections::HashMap;

/// 单条 env 绑定声明。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvBinding {
    pub var: &'static str,
    pub key: &'static str,
    pub priority: u32,
    pub sensitive: bool,
}

/// 统一 env 注册表（ARCHITECTURE §5.6）。
pub static ENV_REGISTRY: &[EnvBinding] = &[
    EnvBinding { var: "ALFRED_MODEL", key: "model", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_PROVIDER", key: "provider", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_API_KEY", key: "provider.api_key", priority: 4, sensitive: true },
    EnvBinding { var: "ALFRED_FALLBACK_MODEL", key: "model_routing.fallback_model", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_BUDGET_USD", key: "budget.max_cost_usd", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_NET_MAX_CONCURRENT", key: "net.max_concurrent", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_NET_MAX_RPS", key: "net.max_rps", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_LOG", key: "log.level", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_PROMPT_OVERRIDE_INTRO", key: "prompt.override.intro", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_PROMPT_OVERRIDE_ROLE", key: "prompt.override.role", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_MEMORY_AUTOSYNC", key: "memory.autosync_to_kg", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_MEMORY_KG_BACKEND", key: "memory.kg_backend", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_COMPACT_AUTO_OFFSET", key: "compact.auto_threshold_offset", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_SANDBOX_PROFILE", key: "sandbox.profile", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_PLUGINS_HOT_RELOAD", key: "plugins.hot_reload", priority: 4, sensitive: false },
];

/// 从环境变量集合构造 env 层 JSON Value。
///
/// `getter` 抽象出 env 读取，便于测试注入。仅注册表内已声明的变量会被消费。
pub fn env_layer(getter: &dyn Fn(&str) -> Option<String>) -> serde_json::Value {
    let mut root = serde_json::Map::new();
    for b in ENV_REGISTRY {
        if let Some(raw) = getter(b.var) {
            let parsed = parse_env_value(b, &raw);
            set_dotted(&mut root, b.key, parsed);
        }
    }
    serde_json::Value::Object(root)
}

/// 按声明 key 的类型做弱类型推断转换（注册表未声明 Rust 类型，按值形态推断）。
fn parse_env_value(b: &EnvBinding, raw: &str) -> serde_json::Value {
    // bool 字段（以 _hot_reload / autosync 命名的开关）
    if b.key.ends_with("_to_kg") || b.key.ends_with("hot_reload") || b.key.ends_with("retry_after_header") {
        if let Some(b) = parse_bool(raw) {
            return serde_json::Value::Bool(b);
        }
    }
    // 数值字段
    if b.key.ends_with("_usd")
        || b.key.ends_with("max_concurrent")
        || b.key.ends_with("max_rps")
        || b.key.ends_with("auto_threshold_offset")
    {
        if let Ok(n) = raw.parse::<f64>() {
            if let Some(num) = serde_json::Number::from_f64(n) {
                return serde_json::Value::Number(num);
            }
        }
        if let Ok(i) = raw.parse::<i64>() {
            return serde_json::Value::Number(serde_json::Number::from(i));
        }
    }
    serde_json::Value::String(raw.to_string())
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// 在 `root` 上按 dotted key 写入 value（创建中间 object）。
fn set_dotted(root: &mut serde_json::Map<String, serde_json::Value>, key: &str, value: serde_json::Value) {
    let parts: Vec<&str> = key.split('.').collect();
    set_dotted_parts(root, &parts, value);
}

fn set_dotted_parts(curr: &mut serde_json::Map<String, serde_json::Value>, parts: &[&str], value: serde_json::Value) {
    if parts.len() == 1 {
        curr.insert(parts[0].to_string(), value);
        return;
    }
    let head = parts[0];
    let entry = curr
        .entry(head.to_string())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if let serde_json::Value::Object(map) = entry {
        set_dotted_parts(map, &parts[1..], value);
    } else {
        // 类型冲突时覆盖为 object
        let mut map = serde_json::Map::new();
        set_dotted_parts(&mut map, &parts[1..], value);
        *entry = serde_json::Value::Object(map);
    }
}

/// 从真实进程 env 构造 env 层。
pub fn env_layer_from_process() -> serde_json::Value {
    env_layer(&|var: &str| std::env::var(var).ok())
}

/// 返回 env 层来源元信息（供 engine 注册 source）。
pub fn env_source() -> super::source::ConfigSource {
    super::source::ConfigSource::new("env", super::source::priority::ENV, None, true)
}

/// 将 env 层 Value 展平为 `(key, value)` 列表，便于合并层按 key 注入。
pub fn flatten_env(value: &serde_json::Value) -> Vec<(String, serde_json::Value)> {
    let mut out = Vec::new();
    flatten_into(value, "", &mut out);
    out
}

fn flatten_into(v: &serde_json::Value, prefix: &str, out: &mut Vec<(String, serde_json::Value)>) {
    match v {
        serde_json::Value::Object(map) => {
            for (k, child) in map {
                let next = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                flatten_into(child, &next, out);
            }
        }
        _ => {
            out.push((prefix.to_string(), v.clone()));
        }
    }
}

/// 把 `flatten_env` 的结果转成 HashMap（同 key 多值取最后一个）。
pub fn env_flat_map(value: &serde_json::Value) -> HashMap<String, serde_json::Value> {
    flatten_env(value).into_iter().collect()
}