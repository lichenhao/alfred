//! kg_bridge — 感知符号 → KG 实体导出
//!
//! 借鉴 ARCHITECTURE.md §10.3：perception 产出的 code symbols 应导出为
//! KG MemoryEntity，使 kg_scoped_recall 能召回代码结构知识。

use std::sync::Arc;

use alfred_core::{CallEdge, MemoryEngine, Symbol};
use alfred_proto::{EntityKind, MemoryEntity, MemoryRelation, RelationKind};

/// 将 perception symbols 导出为 KG entities + relations
///
/// 每个符号变为一个 `MemoryEntity`（kind = Pattern），
/// 调用边变为 `MemoryRelation`（kind = Calls）。
pub async fn export_symbols_to_kg(
    memory: &Arc<dyn MemoryEngine>,
    symbols_by_path: &[(std::path::PathBuf, Vec<Symbol>)],
    call_edges: &[(std::path::PathBuf, Vec<CallEdge>)],
) -> Result<usize, alfred_proto::MemoryError> {
    let mut exported = 0usize;

    // 导出符号为 KG 实体
    for (_path, symbols) in symbols_by_path {
        for sym in symbols {
            let entity = MemoryEntity {
                id: format!("symbol:{}", sym.name),
                kind: EntityKind::Pattern,
                content: format!(
                    "{:?} {} at {}:{}",
                    sym.kind, sym.name, sym.location.path.display(), sym.location.line
                ),
                metadata: serde_json::json!({
                    "name": sym.name,
                    "kind": format!("{:?}", sym.kind),
                    "file": sym.location.path.display().to_string(),
                    "line": sym.location.line,
                }),
            };
            memory.kg_upsert(entity, vec![]).await?;
            exported += 1;
        }
    }

    // 导出调用边为 KG 关系
    for (_path, edges) in call_edges {
        for edge in edges {
            let relation = MemoryRelation {
                from: format!("symbol:{}", edge.caller),
                to: format!("symbol:{}", edge.callee),
                kind: RelationKind::Calls,
            };
            // 使用一个占位实体触发 upsert（确保 from/to 实体存在）
            let placeholder = MemoryEntity {
                id: format!("symbol:{}", edge.caller),
                kind: EntityKind::Pattern,
                content: edge.caller.clone(),
                metadata: serde_json::json!({"source": "callgraph"}),
            };
            memory.kg_upsert(placeholder, vec![relation]).await?;
        }
    }

    tracing::info!(exported = exported, "kg_bridge: exported symbols to KG");
    Ok(exported)
}
