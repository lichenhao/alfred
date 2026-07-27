//! alfred-perception — 基于文件扫描的 PerceptionEngine 实现
//!
//! 当前用 tree-sitter-rust AST 提供符号查询、调用图、项目结构等能力。
//! 多语言改造见 issues/P-01。LSP 状态始终为 `Unavailable`。

mod engine;
mod symbols;
mod deps;
mod project;
mod callgraph;
mod ast;
mod store;

pub use engine::FileBasedPerceptionEngine;
pub use store::PerceptionStore;

// Re-export core/proto types for downstream consumers
pub use alfred_core::{
    AstTree, AstNode, CallEdge, CallGraph, CallNode, DepEdge, DepGraph, DepKind, DepNode,
    Diagnostic, DiagnosticSeverity, Location, LspStatus, PerceptionEngine, ProjectNodeKind,
    ProjectTree, ProjectTreeNode, Symbol, SymbolKind,
};
pub use alfred_proto::PerceptionError;