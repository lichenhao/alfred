//! 集成测试：依赖图

use std::fs;

use alfred_perception::{DepKind, FileBasedPerceptionEngine, PerceptionEngine};

#[tokio::test]
async fn dependency_graph_cargo_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    fs::write(
        root.join("Cargo.toml"),
        r#"
[package]
name = "demo"
version = "0.1.0"

[dependencies]
serde = "1"
tokio = "1"

[dev-dependencies]
tempfile = "3"
"#,
    )
    .unwrap();

    let engine = FileBasedPerceptionEngine::new(root);
    let graph = engine.dependency_graph(root).await.unwrap();

    let labels: Vec<&str> = graph.nodes.iter().map(|n| n.label.as_str()).collect();
    assert!(labels.contains(&"demo"));
    assert!(labels.contains(&"serde"));
    assert!(labels.contains(&"tokio"));
    assert!(labels.contains(&"tempfile"));

    let has_edge = |from: &str, to: &str, kind: DepKind| -> bool {
        graph.edges.iter().any(|e| {
            e.from.contains(from) && e.to == to && e.kind == kind
        })
    };
    assert!(has_edge("demo", "serde", DepKind::Depends));
    assert!(has_edge("demo", "tokio", DepKind::Depends));
    assert!(has_edge("demo", "tempfile", DepKind::DevDepends));
}

#[tokio::test]
async fn dependency_graph_package_json() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    fs::create_dir_all(root.join("web")).unwrap();
    fs::write(
        root.join("web").join("package.json"),
        r#"
{
  "name": "webapp",
  "dependencies": { "react": "^18" },
  "devDependencies": { "jest": "^29" }
}
"#,
    )
    .unwrap();

    let engine = FileBasedPerceptionEngine::new(root);
    let graph = engine.dependency_graph(root).await.unwrap();

    let labels: Vec<&str> = graph.nodes.iter().map(|n| n.label.as_str()).collect();
    assert!(labels.contains(&"webapp"));
    assert!(labels.contains(&"react"));
    assert!(labels.contains(&"jest"));

    let has_edge = |to: &str, kind: DepKind| -> bool {
        graph
            .edges
            .iter()
            .any(|e| e.to == to && e.kind == kind)
    };
    assert!(has_edge("react", DepKind::Depends));
    assert!(has_edge("jest", DepKind::DevDepends));
}

#[tokio::test]
async fn dependency_graph_empty_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let engine = FileBasedPerceptionEngine::new(tmp.path());
    let graph = engine
        .dependency_graph(tmp.path())
        .await
        .unwrap();
    assert!(graph.nodes.is_empty());
    assert!(graph.edges.is_empty());
}