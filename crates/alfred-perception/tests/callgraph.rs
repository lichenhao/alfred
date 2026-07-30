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
async fn diagnostics_returns_empty_for_valid_code() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.rs");
    fs::write(&path, "fn main() {}\n").unwrap();

    let engine = FileBasedPerceptionEngine::with_cwd();
    // tree-sitter 诊断：有效代码应无诊断
    let result = engine.diagnostics(&path).await;
    assert!(result.is_ok(), "diagnostics should succeed with tree-sitter");
    assert!(result.unwrap().is_empty(), "valid code should have no diagnostics");
}

#[tokio::test]
async fn lsp_status_unavailable() {
    let engine = FileBasedPerceptionEngine::with_cwd();
    use alfred_perception::LspStatus;
    // tree-sitter 提供语法诊断，但完整 LSP 未实现
    assert_eq!(engine.lsp_status(), LspStatus::Unavailable);
}

#[tokio::test]
async fn diagnostics_detects_syntax_errors_in_broken_code() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("broken.rs");
    // Missing closing brace — tree-sitter should produce ERROR/MISSING nodes
    fs::write(&path, "fn main() {\n    let x = 42\n}\n").unwrap();

    let engine = FileBasedPerceptionEngine::with_cwd();
    let result = engine.diagnostics(&path).await;
    assert!(result.is_ok(), "diagnostics should succeed with tree-sitter");
    let diags = result.unwrap();
    assert!(!diags.is_empty(), "broken code should produce at least 1 diagnostic");
    assert_eq!(diags[0].severity, alfred_perception::DiagnosticSeverity::Error);
    assert!(diags[0].location.line > 0, "diagnostic should have valid line number");
}

#[tokio::test]
async fn diagnostics_detects_missing_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("missing.rs");
    // Missing semicolon — tree-sitter may produce MISSING node
    fs::write(&path, "fn broken() {\n    let x = 42\n    println!(\"{}\", x)\n}\n").unwrap();

    let engine = FileBasedPerceptionEngine::with_cwd();
    let result = engine.diagnostics(&path).await;
    assert!(result.is_ok(), "diagnostics should succeed");
    let diags = result.unwrap();
    // Should have at least one error (missing semicolons)
    assert!(!diags.is_empty(), "code with missing semicolons should produce diagnostics");
}

#[tokio::test]
async fn diagnostics_on_nonexistent_file_returns_err() {
    let engine = FileBasedPerceptionEngine::with_cwd();
    let result = engine.diagnostics(std::path::Path::new("/nonexistent/file.rs")).await;
    assert!(result.is_err(), "nonexistent file should return error");
}