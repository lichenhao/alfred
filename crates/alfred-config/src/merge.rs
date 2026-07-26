//! 合并逻辑：last-wins / deny-first / array-concat（ARCHITECTURE §5.3）。

use crate::schema::{field_meta, is_sensitive_subtree, MergeStrategy};
use crate::source::SourceLayer;

/// 把多层来源按字段语义合并为单一 JSON Value。
///
/// `layers` 须按 priority 升序排列（defaults 在前，cli 在后）。
/// 合并后顶层对象包含所有层出现过的 key。
pub fn merge_layers(layers: &[SourceLayer]) -> serde_json::Value {
    // 收集每个 leaf key 的 (priority, trusted, value) 序列。
    let mut leaves: Vec<(String, Vec<(u32, bool, serde_json::Value)>)> = Vec::new();
    let mut leaf_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();

    for layer in layers {
        let flat = flatten(layer.value.clone(), "");
        for (key, val) in flat {
            let idx = match leaf_index.get(&key) {
                Some(&i) => i,
                None => {
                    let i = leaves.len();
                    leaves.push((key.clone(), Vec::new()));
                    leaf_index.insert(key.clone(), i);
                    i
                }
            };
            leaves[idx].1.push((layer.source.priority, layer.source.trusted, val));
        }
    }

    // 逐 leaf 合并，再重组回嵌套对象。
    let mut root = serde_json::Map::new();
    for (key, entries) in leaves {
        let (sensitive, strategy) = field_meta(&key);
        let merged = merge_leaf(&key, sensitive, strategy, &entries);
            set_dotted(&mut root, &key, merged);
    }
    serde_json::Value::Object(root)
}

/// 合并单个 leaf key 的多来源值。
fn merge_leaf(
    _key: &str,
    _sensitive: bool,
    strategy: MergeStrategy,
    entries: &[(u32, bool, serde_json::Value)],
) -> serde_json::Value {
    match strategy {
        MergeStrategy::LastWins => {
            // 高优先级覆盖；entries 已按 priority 升序，取最后一个。
            entries.last().map(|(_, _, v)| v.clone()).unwrap_or(serde_json::Value::Null)
        }
        MergeStrategy::Sensitive => {
            // sensitive：只从 trusted=true 来源取，最高优先级胜出。
            // deny-first 语义由 DenyFirst 分支处理；这里 Sensitive 用于
            // 单值字段（如 api_key）：非 trusted 来源一律忽略。
            let trusted: Vec<&(u32, bool, serde_json::Value)> =
                entries.iter().filter(|(_, trusted, _)| *trusted).collect();
            trusted
                .last()
                .map(|(_, _, v)| v.clone())
                .unwrap_or(serde_json::Value::Null)
        }
        MergeStrategy::DenyFirst => {
            // permissions 子树：deny-first。任一层 deny 即 deny。
            // 对象型字段：合并时若任一层显式声明 deny 子结构，保留 deny。
            // 这里按对象深合并，deny 字段数组 concat，且 deny 优先级最高。
            // 简化策略：对象深合并，子数组按 ArrayConcat；非对象取 last-wins。
            deep_merge_objects(entries)
        }
        MergeStrategy::ArrayConcat => {
            // 高优先级在前。
            let mut out = Vec::new();
            for (_, _, v) in entries.iter().rev() {
                if let Some(arr) = v.as_array() {
                    out.extend(arr.iter().cloned());
                } else if !v.is_null() {
                    out.push(v.clone());
                }
            }
            serde_json::Value::Array(out)
        }
    }
}

/// 对象深合并（用于 permissions 等复合敏感字段）。
/// 数组子字段按 ArrayConcat（高优先级在前），普通子字段 last-wins。
fn deep_merge_objects(entries: &[(u32, bool, serde_json::Value)]) -> serde_json::Value {
    // 收集所有对象层；非对象层按 last-wins 覆盖。
    let mut merged = serde_json::Map::new();
    // 按 priority 升序处理，后处理高优先级覆盖。
    for (_, _, v) in entries {
        if let Some(obj) = v.as_object() {
            for (k, child) in obj {
                // 子字段为数组时 concat，否则 last-wins。
                let existing = merged.get(k).cloned();
                let next = match (existing, child) {
                    (Some(serde_json::Value::Array(mut a)), serde_json::Value::Array(b)) => {
                        // 高优先级（当前）在前。
                        let mut out = b.clone();
                        out.append(&mut a);
                        serde_json::Value::Array(out)
                    }
                    _ => child.clone(),
                };
                merged.insert(k.clone(), next);
            }
        } else if !v.is_null() {
            // 非对象覆盖（极少见）。
            return v.clone();
        }
    }
    serde_json::Value::Object(merged)
}

/// 将 JSON Value 展平为 `(dotted_key, leaf_value)` 列表。
fn flatten(v: serde_json::Value, prefix: &str) -> Vec<(String, serde_json::Value)> {
    let mut out = Vec::new();
    flatten_into(v, prefix, &mut out);
    out
}

fn flatten_into(v: serde_json::Value, prefix: &str, out: &mut Vec<(String, serde_json::Value)>) {
    match v {
        serde_json::Value::Object(map) => {
            for (k, child) in map {
                let next = if prefix.is_empty() { k } else { format!("{prefix}.{k}") };
                flatten_into(child, &next, out);
            }
        }
        serde_json::Value::Array(arr) => {
            // 数组作为整体 leaf 保留（不展开索引），便于 ArrayConcat。
            out.push((prefix.to_string(), serde_json::Value::Array(arr)));
        }
        other => {
            out.push((prefix.to_string(), other));
        }
    }
}

/// 在 `root` 上按 dotted key 写入 value。
fn set_dotted(root: &mut serde_json::Map<String, serde_json::Value>, key: &str, value: serde_json::Value) {
    let parts: Vec<&str> = key.split('.').collect();
    set_dotted_parts(root, &parts, value);
}

fn set_dotted_parts(curr: &mut serde_json::Map<String, serde_json::Value>, parts: &[&str], value: serde_json::Value) {
    if parts.is_empty() {
        return;
    }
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
        let mut map = serde_json::Map::new();
        set_dotted_parts(&mut map, &parts[1..], value);
        *entry = serde_json::Value::Object(map);
    }
}

/// 判断某 key 是否属于 sensitive 子树（暴露给 engine 用于 set 校验）。
pub fn sensitive_subtree(key: &str) -> bool {
    is_sensitive_subtree(key)
}

/// 按 dotted path 从 JSON Value 取值。
pub fn get_by_path<'a>(root: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    let mut curr = root;
    for part in key.split('.') {
        curr = curr.get(part)?;
    }
    Some(curr)
}

/// 按 dotted path 写入 JSON Value（创建中间 object）。
pub fn set_dotted_value(root: &mut serde_json::Value, key: &str, value: serde_json::Value) {
    let parts: Vec<&str> = key.split('.').collect();
    if !root.is_object() {
        *root = serde_json::Value::Object(serde_json::Map::new());
    }
    if let serde_json::Value::Object(map) = root {
        set_dotted_parts(map, &parts, value);
    }
}