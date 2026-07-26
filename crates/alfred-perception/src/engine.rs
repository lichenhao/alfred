//! FileBasedPerceptionEngine 实现

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use parking_lot::RwLock;
use tracing::debug;

use alfred_core::{
    AstTree, CallGraph, DepGraph, Diagnostic, LspStatus, Location, PerceptionEngine, ProjectTree,
    Symbol,
};
use alfred_proto::PerceptionError;

use crate::{ast, callgraph, deps, project, symbols};

/// 基于文件扫描的感知引擎。
///
/// 无 LSP 集成；所有能力均通过正则 + 目录扫描实现。
/// 缓存最近扫描的符号表，用于 definitions / references 查询。
pub struct FileBasedPerceptionEngine {
    root: PathBuf,
    /// 已索引的源文件 → 符号列表
    symbols_cache: RwLock<Vec<(PathBuf, Vec<Symbol>)>>,
}

impl FileBasedPerceptionEngine {
    /// 创建引擎，`root` 为项目根目录（用于 project_structure / 依赖扫描）。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            symbols_cache: RwLock::new(Vec::new()),
        }
    }

    /// 创建无根目录的引擎（根目录为当前工作目录）。
    pub fn with_cwd() -> Self {
        Self::new(PathBuf::from("."))
    }

    fn root(&self) -> &Path {
        &self.root
    }

    /// 确保缓存中包含给定路径的符号，返回该路径的符号克隆。
    fn ensure_symbols(&self, path: &Path) -> Result<Vec<Symbol>, PerceptionError> {
        {
            let cache = self.symbols_cache.read();
            for (p, syms) in cache.iter() {
                if p == path {
                    return Ok(syms.clone());
                }
            }
        }

        let syms = symbols::extract_symbols(path)?;
        let mut cache = self.symbols_cache.write();
        cache.push((path.to_path_buf(), syms.clone()));
        debug!(path = ?path, count = syms.len(), "indexed symbols");
        Ok(syms)
    }

    /// 全量扫描项目根目录下所有源文件，填充缓存。
    fn full_scan(&self) -> Result<(), PerceptionError> {
        let files = project::collect_source_files(self.root())?;
        let mut cache = self.symbols_cache.write();
        cache.clear();
        for f in files {
            match symbols::extract_symbols(&f) {
                Ok(syms) => cache.push((f, syms)),
                Err(e) => {
                    debug!(error = ?e, "skip file during full scan");
                }
            }
        }
        Ok(())
    }
}

#[async_trait]
impl PerceptionEngine for FileBasedPerceptionEngine {
    async fn symbols(&self, path: &Path) -> Result<Vec<Symbol>, PerceptionError> {
        self.ensure_symbols(path)
    }

    async fn definitions(&self, symbol: &str) -> Result<Vec<Location>, PerceptionError> {
        self.full_scan()?;
        let cache = self.symbols_cache.read();
        let mut out = Vec::new();
        for (_p, syms) in cache.iter() {
            for s in syms {
                if s.name == symbol {
                    out.push(s.location.clone());
                }
            }
        }
        Ok(out)
    }

    async fn references(&self, symbol: &str) -> Result<Vec<Location>, PerceptionError> {
        self.full_scan()?;
        let cache = self.symbols_cache.read();
        let mut out = Vec::new();
        for (path, _syms) in cache.iter() {
            if let Ok(content) = std::fs::read_to_string(path) {
                for (i, line) in content.lines().enumerate() {
                    if line.contains(symbol) {
                        // 跳过显然是定义的行（含 `fn ` / `struct ` 等前缀）
                        if symbols::looks_like_definition(line, symbol) {
                            continue;
                        }
                        let col = line.find(symbol).map(|p| p as u32).unwrap_or(0);
                        out.push(Location {
                            path: path.clone(),
                            line: i as u32 + 1,
                            column: col + 1,
                            end_line: None,
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    async fn diagnostics(&self, _path: &Path) -> Result<Vec<Diagnostic>, PerceptionError> {
        // 无 LSP 集成，返回空诊断
        Ok(Vec::new())
    }

    async fn ast(&self, path: &Path) -> Result<AstTree, PerceptionError> {
        ast::build_ast(path)
    }

    async fn dependency_graph(&self, cwd: &Path) -> Result<DepGraph, PerceptionError> {
        deps::build_dependency_graph(cwd)
    }

    async fn call_graph(&self, cwd: &Path) -> Result<CallGraph, PerceptionError> {
        callgraph::build_call_graph(cwd)
    }

    async fn project_structure(&self, cwd: &Path) -> Result<ProjectTree, PerceptionError> {
        project::build_project_tree(cwd)
    }

    fn lsp_status(&self) -> LspStatus {
        LspStatus::Unavailable
    }
}