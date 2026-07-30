//! PerceptionEngine trait + Symbol/Location/Diagnostic 等
//!
//! 感知引擎提供代码理解能力（符号查询、AST、依赖图、LSP 集成）。

use std::path::{Path, PathBuf};

use async_trait::async_trait;

use alfred_proto::PerceptionError;

/// 感知引擎 trait
#[async_trait]
pub trait PerceptionEngine: Send + Sync {
    async fn symbols(&self, path: &Path) -> Result<Vec<Symbol>, PerceptionError>;
    async fn definitions(&self, symbol: &str) -> Result<Vec<Location>, PerceptionError>;
    async fn references(&self, symbol: &str) -> Result<Vec<Location>, PerceptionError>;
    async fn diagnostics(&self, path: &Path) -> Result<Vec<Diagnostic>, PerceptionError>;
    async fn ast(&self, path: &Path) -> Result<AstTree, PerceptionError>;
    async fn dependency_graph(&self, cwd: &Path) -> Result<DepGraph, PerceptionError>;
    async fn call_graph(&self, cwd: &Path) -> Result<CallGraph, PerceptionError>;
    async fn project_structure(&self, cwd: &Path) -> Result<ProjectTree, PerceptionError>;
    fn lsp_status(&self) -> LspStatus;
}

/// 符号
#[derive(Debug, Clone)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    pub location: Location,
}

/// 符号类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Struct,
    Enum,
    Trait,
    Module,
    Constant,
    TypeAlias,
    Macro,
}

/// 代码位置
#[derive(Debug, Clone)]
pub struct Location {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub end_line: Option<u32>,
}

/// 诊断信息
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub location: Location,
    pub code: Option<String>,
}

/// 诊断严重级别
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

/// AST 树（简化表示）
#[derive(Debug, Clone)]
pub struct AstTree {
    pub root: AstNode,
}

/// AST 节点
#[derive(Debug, Clone)]
pub struct AstNode {
    pub kind: String,
    pub text: String,
    pub children: Vec<AstNode>,
    pub start_line: u32,
    pub end_line: u32,
}

/// 依赖图
#[derive(Debug, Clone)]
pub struct DepGraph {
    pub nodes: Vec<DepNode>,
    pub edges: Vec<DepEdge>,
}

/// 依赖图节点
#[derive(Debug, Clone)]
pub struct DepNode {
    pub id: String,
    pub label: String,
    pub kind: String,
}

/// 依赖图边
#[derive(Debug, Clone)]
pub struct DepEdge {
    pub from: String,
    pub to: String,
    pub kind: DepKind,
}

/// 依赖关系类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepKind {
    Depends,
    DevDepends,
    Provides,
}

/// 调用图
#[derive(Debug, Clone)]
pub struct CallGraph {
    pub nodes: Vec<CallNode>,
    pub edges: Vec<CallEdge>,
}

#[derive(Debug, Clone)]
pub struct CallNode {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct CallEdge {
    pub caller: String,
    pub callee: String,
}

/// 项目结构树
#[derive(Debug, Clone)]
pub struct ProjectTree {
    pub root: ProjectTreeNode,
}

#[derive(Debug, Clone)]
pub struct ProjectTreeNode {
    pub name: String,
    pub kind: ProjectNodeKind,
    pub children: Vec<ProjectTreeNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectNodeKind {
    Directory,
    File,
    Module,
}

/// LSP 状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LspStatus {
    Warming,
    Ready,
    Unavailable,
}

/// NoopPerceptionEngine — 诚实的"无感知能力"实现
/// 不伪装有数据，而是返回 Err 告知调用方感知不可用
pub struct NoopPerceptionEngine;

#[async_trait]
impl PerceptionEngine for NoopPerceptionEngine {
    async fn symbols(&self, _path: &Path) -> Result<Vec<Symbol>, PerceptionError> {
        Err(PerceptionError::LspUnavailable)
    }
    async fn definitions(&self, _query: &str) -> Result<Vec<Location>, PerceptionError> {
        Err(PerceptionError::LspUnavailable)
    }
    async fn references(&self, _query: &str) -> Result<Vec<Location>, PerceptionError> {
        Err(PerceptionError::LspUnavailable)
    }
    async fn diagnostics(&self, _path: &Path) -> Result<Vec<Diagnostic>, PerceptionError> {
        Err(PerceptionError::LspUnavailable)
    }
    async fn ast(&self, _path: &Path) -> Result<AstTree, PerceptionError> {
        Err(PerceptionError::LspUnavailable)
    }
    async fn dependency_graph(&self, _path: &Path) -> Result<DepGraph, PerceptionError> {
        Err(PerceptionError::LspUnavailable)
    }
    async fn call_graph(&self, _path: &Path) -> Result<CallGraph, PerceptionError> {
        Err(PerceptionError::LspUnavailable)
    }
    async fn project_structure(&self, path: &Path) -> Result<ProjectTree, PerceptionError> {
        // project_structure 可以从文件系统直接读取，不需要 LSP
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        Ok(ProjectTree {
            root: ProjectTreeNode {
                name,
                kind: ProjectNodeKind::Directory,
                children: vec![],
            },
        })
    }
    fn lsp_status(&self) -> LspStatus {
        LspStatus::Unavailable
    }
}