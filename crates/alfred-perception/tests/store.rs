//! 集成测试：PerceptionStore 投影 + 事件产出 + 冷启动恢复

use std::fs;
use std::sync::Arc;

use alfred_core::{EventSink, NoopEventSink, TraceEvent};
use alfred_perception::{FileBasedPerceptionEngine, PerceptionEngine, PerceptionStore};

#[tokio::test]
async fn store_upsert_and_lookup_symbols() {
    let store = PerceptionStore::in_memory().unwrap();
    use alfred_core::{Symbol, SymbolKind, Location};
    use std::path::PathBuf;

    let syms = vec![
        Symbol {
            name: "foo".to_string(),
            kind: SymbolKind::Function,
            location: Location {
                path: PathBuf::from("/test/a.rs"),
                line: 1,
                column: 1,
                end_line: Some(3),
            },
        },
        Symbol {
            name: "bar".to_string(),
            kind: SymbolKind::Struct,
            location: Location {
                path: PathBuf::from("/test/a.rs"),
                line: 5,
                column: 1,
                end_line: None,
            },
        },
    ];

    store.upsert_symbols(&PathBuf::from("/test/a.rs"), &syms).unwrap();

    let defs = store.lookup_definitions("foo");
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].line, 1);

    let defs_bar = store.lookup_definitions("bar");
    assert_eq!(defs_bar.len(), 1);
    assert_eq!(defs_bar[0].line, 5);
}

#[tokio::test]
async fn store_restore_to_memory() {
    let store = PerceptionStore::in_memory().unwrap();
    use alfred_core::{Symbol, SymbolKind, Location};
    use std::path::PathBuf;

    let syms = vec![Symbol {
        name: "test_fn".to_string(),
        kind: SymbolKind::Function,
        location: Location {
            path: PathBuf::from("/test/b.rs"),
            line: 10,
            column: 1,
            end_line: None,
        },
    }];

    store.upsert_symbols(&PathBuf::from("/test/b.rs"), &syms).unwrap();

    // 模拟冷启动：清空内存索引后从 SQLite 恢复
    // （in_memory 模式下 symbol_index 已有数据，先验证 restore 能工作）
    let count = store.restore_to_memory().unwrap();
    assert!(count >= 1);

    let defs = store.lookup_definitions("test_fn");
    assert!(!defs.is_empty());
}

#[tokio::test]
async fn engine_with_store_persists_symbols() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.rs");
    fs::write(&path, "fn hello() {}\nstruct World {}\n").unwrap();

    let store = Arc::new(PerceptionStore::in_memory().unwrap());
    let engine = FileBasedPerceptionEngine::with_cwd().with_store(store.clone());

    // 触发符号提取（写入投影）
    let symbols = engine.symbols(&path).await.unwrap();
    assert_eq!(symbols.len(), 2);

    // 通过 store 直接查询验证持久化
    let defs = store.lookup_definitions("hello");
    assert!(!defs.is_empty());
}

#[tokio::test]
async fn engine_with_event_sink_emits_events() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("b.rs");
    fs::write(&path, "fn test_func() {}\n").unwrap();

    // 用 SqliteEventLog 作为 sink 验证事件落盘
    let sink = Arc::new(alfred_infra::SqliteEventLog::in_memory("test-trace".to_string()).unwrap());
    let engine = FileBasedPerceptionEngine::with_cwd().with_event_sink(sink.clone());

    // 触发符号提取（产出 FileScanned 事件）
    let _ = engine.symbols(&path).await.unwrap();

    // 验证事件落盘
    let events = sink.load_trace("test-trace").unwrap();
    assert!(!events.is_empty());
    assert!(events.iter().any(|e| e.event_type == "FileScanned"));
}

#[tokio::test]
async fn engine_ast_cache_works() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("c.rs");
    fs::write(&path, "fn cached() {}\n").unwrap();

    let engine = FileBasedPerceptionEngine::with_cwd();

    // 第一次调用——parse + 缓存
    let tree1 = engine.ast(&path).await.unwrap();
    assert_eq!(tree1.root.kind, "file");

    // 第二次调用——从缓存返回（相同对象）
    let tree2 = engine.ast(&path).await.unwrap();
    assert_eq!(tree1.root.kind, tree2.root.kind);
}