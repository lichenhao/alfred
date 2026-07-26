//! alfred-perception — 基于文件扫描的 PerceptionEngine 实现
//!
//! Wave 2 B4：不依赖 tree-sitter / LSP，使用正则 + 文件扫描提供
//! 符号查询、依赖图、项目结构等能力。LSP 状态始终为 `Unavailable`。

mod engine;
mod symbols;
mod deps;
mod project;
mod callgraph;
mod ast;

pub use engine::FileBasedPerceptionEngine;

// Re-export core/proto types for downstream consumers
pub use alfred_core::{
    AstTree, AstNode, CallEdge, CallGraph, CallNode, DepEdge, DepGraph, DepKind, DepNode,
    Diagnostic, DiagnosticSeverity, Location, LspStatus, PerceptionEngine, ProjectNodeKind,
    ProjectTree, ProjectTreeNode, Symbol, SymbolKind,
};
pub use alfred_proto::PerceptionError;