//! 集成测试：项目结构树

use std::fs;

use alfred_perception::FileBasedPerceptionEngine;
use alfred_perception::{PerceptionEngine, ProjectNodeKind};

#[tokio::test]
async fn project_structure_basic() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
    fs::write(root.join("src").join("lib.rs"), "pub fn x() {}\n").unwrap();
    fs::write(root.join("src").join("main.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join("tests").join("t.rs"), "#[test] fn t() {}\n").unwrap();

    let engine = FileBasedPerceptionEngine::new(root);
    let tree = engine.project_structure(root).await.unwrap();

    // 根目录本身不含 mod.rs/lib.rs/main.rs，应为 Directory
    assert_eq!(tree.root.kind, ProjectNodeKind::Directory);
    let names: Vec<&str> = tree
        .root
        .children
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert!(names.contains(&"src"));
    assert!(names.contains(&"tests"));
    assert!(names.contains(&"Cargo.toml"));

    let src = tree
        .root
        .children
        .iter()
        .find(|c| c.name == "src")
        .unwrap();
    assert_eq!(src.kind, ProjectNodeKind::Module);

    let lib = src.children.iter().find(|c| c.name == "lib.rs").unwrap();
    assert_eq!(lib.kind, ProjectNodeKind::File);
}

#[tokio::test]
async fn project_structure_skips_hidden_and_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    fs::create_dir_all(root.join("target")).unwrap();
    fs::create_dir_all(root.join(".hidden")).unwrap();
    fs::write(root.join("target").join("out.o"), "binary").unwrap();
    fs::write(root.join(".env"), "secret").unwrap();

    let engine = FileBasedPerceptionEngine::new(root);
    let tree = engine.project_structure(root).await.unwrap();

    let names: Vec<&str> = tree
        .root
        .children
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert!(!names.contains(&"target"));
    assert!(!names.contains(&".hidden"));
    assert!(!names.contains(&".env"));
}