//! 集成测试：调用图 + AST + definitions/references

use std::fs;

use alfred_perception::FileBasedPerceptionEngine;
use alfred_perception::PerceptionEngine;

#[tokio::test]
async fn call_graph_detects_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src").join("lib.rs"),
        r#"
pub fn alpha() {
    beta();
    gamma();
}

pub fn beta() {
    gamma();
}

pub fn gamma() {}
"#,
    )
    .unwrap();

    let engine = FileBasedPerceptionEngine::new(root);
    let graph = engine.call_graph(root).await.unwrap();

    let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    assert!(ids.contains(&"alpha"));
    assert!(ids.contains(&"beta"));
    assert!(ids.contains(&"gamma"));

    let has_edge = |caller: &str, callee: &str| -> bool {
        graph
            .edges
            .iter()
            .any(|e| e.caller == caller && e.callee == callee)
    };
    assert!(has_edge("alpha", "beta"));
    assert!(has_edge("alpha", "gamma"));
    assert!(has_edge("beta", "gamma"));
}

#[tokio::test]
async fn ast_returns_file_root() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.rs");
    fs::write(&path, "fn foo() {}\nfn bar() {}\n").unwrap();

    let engine = FileBasedPerceptionEngine::with_cwd();
    let tree = engine.ast(&path).await.unwrap();

    assert_eq!(tree.root.kind, "file");
    assert!(!tree.root.children.is_empty());
    assert!(tree
        .root
        .children
        .iter()
        .any(|c| c.kind == "function" && c.text.contains("foo")));
}

#[tokio::test]
async fn definitions_and_references() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("src")).unwrap();
    let path = root.join("src").join("lib.rs");
    fs::write(
        &path,
        r#"
pub fn helper() {}

pub fn caller() {
    helper();
}
"#,
    )
    .unwrap();

    let engine = FileBasedPerceptionEngine::new(root);

    let defs = engine.definitions("helper").await.unwrap();
    assert_eq!(defs.len(), 1, "expected one definition");
    assert_eq!(defs[0].line, 2);

    let refs = engine.references("helper").await.unwrap();
    // 应至少有一个引用（在 caller 中调用，位于第 5 行）
    assert!(refs.iter().any(|l| l.line == 5), "no reference at call site; refs: {:?}", refs);
}

#[tokio::test]
async fn diagnostics_returns_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.rs");
    fs::write(&path, "fn main() {}\n").unwrap();

    let engine = FileBasedPerceptionEngine::with_cwd();
    let diags = engine.diagnostics(&path).await.unwrap();
    assert!(diags.is_empty());
}

#[tokio::test]
async fn lsp_status_unavailable() {
    let engine = FileBasedPerceptionEngine::with_cwd();
    use alfred_perception::LspStatus;
    assert_eq!(engine.lsp_status(), LspStatus::Unavailable);
}