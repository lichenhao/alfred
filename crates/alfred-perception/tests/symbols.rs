//! 集成测试：符号提取

use std::fs;
use std::path::{Path, PathBuf};

use alfred_perception::FileBasedPerceptionEngine;
use alfred_perception::{PerceptionEngine, SymbolKind};

fn write_sample_rust(dir: &Path) -> PathBuf {
    let path = dir.join("sample.rs");
    fs::write(
        &path,
        r#"
//! module doc
use std::path::Path;

pub struct Foo {
    x: u32,
}

pub enum Color {
    Red,
    Green,
}

pub trait Handler {
    fn handle(&self);
}

pub async fn do_work(input: u32) -> u32 {
    let local = input + 1;
    local
}

fn private_helper() {}

const MAX: u32 = 42;

type Id = u64;

macro_rules! vec2 {
    ($($e:expr),*) => {{ vec![$($e),*] }};
}
"#,
    )
    .unwrap();
    path
}

#[tokio::test]
async fn symbols_extracts_all_kinds() {
    let tmp = tempfile::tempdir().unwrap();
    let path = write_sample_rust(tmp.path());

    let engine = FileBasedPerceptionEngine::with_cwd();
    let symbols = engine.symbols(&path).await.unwrap();

    let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"Foo"), "missing struct Foo: {:?}", names);
    assert!(names.contains(&"Color"), "missing enum Color");
    assert!(names.contains(&"Handler"), "missing trait Handler");
    assert!(names.contains(&"do_work"), "missing fn do_work");
    assert!(names.contains(&"private_helper"), "missing fn private_helper");
    assert!(names.contains(&"MAX"), "missing const MAX");
    assert!(names.contains(&"Id"), "missing type Id");
    assert!(names.contains(&"vec2"), "missing macro vec2");

    // 类型校验
    let kind_of = |n: &str| {
        symbols
            .iter()
            .find(|s| s.name == n)
            .map(|s| s.kind)
            .unwrap()
    };
    assert_eq!(kind_of("Foo"), SymbolKind::Struct);
    assert_eq!(kind_of("Color"), SymbolKind::Enum);
    assert_eq!(kind_of("Handler"), SymbolKind::Trait);
    assert_eq!(kind_of("do_work"), SymbolKind::Function);
    assert_eq!(kind_of("MAX"), SymbolKind::Constant);
    assert_eq!(kind_of("Id"), SymbolKind::TypeAlias);
    assert_eq!(kind_of("vec2"), SymbolKind::Macro);
}

#[tokio::test]
async fn symbols_locations_have_line_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let path = write_sample_rust(tmp.path());

    let engine = FileBasedPerceptionEngine::with_cwd();
    let symbols = engine.symbols(&path).await.unwrap();

    let foo = symbols.iter().find(|s| s.name == "Foo").unwrap();
    assert!(foo.location.line >= 1);
    assert_eq!(foo.location.path, path);
    assert!(foo.location.column >= 1);
}

#[tokio::test]
async fn symbols_missing_file_returns_error() {
    let engine = FileBasedPerceptionEngine::with_cwd();
    let missing = PathBuf::from("nonexistent_path_foo.rs");
    let err = engine.symbols(&missing).await.unwrap_err();
    assert!(
        matches!(err, alfred_proto::PerceptionError::NotFound(_)),
        "unexpected error: {:?}",
        err
    );
}