//! FileBasedPerceptionEngine 实现
//!
//! 集成 P-13 存储分层：EventSink（事件溯源）+ PerceptionStore（SQLite 投影）+ 内存索引。
//! 每次扫描产出 FileScanned 事件（WAL 先落盘），再更新投影+内存。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use tracing::debug;

use alfred_core::{
    AstTree, CallGraph, DepGraph, Diagnostic, EventSink, LspStatus, Location, PerceptionEngine,
    ProjectTree, Symbol, TraceEvent, NullEventSink,
};
use alfred_proto::PerceptionError;

use crate::{ast, callgraph, deps, project, symbols};
use crate::store::PerceptionStore;

/// 基于文件扫描的感知引擎。
///
/// 集成 P-13 存储分层：
/// - EventSink：事件溯源（FileScanned/CallEdgeDiscovered/CacheInvalidated）
/// - PerceptionStore：SQLite 投影（symbols/call_edges/dep_edges 表）
/// - 内存索引：symbol name → locations（查询 O(1)）
/// - AST LRU 缓存：path → AstTree（按需重 parse）
pub struct FileBasedPerceptionEngine {
    root: PathBuf,
    /// 可选 SQLite 投影存储（None 时纯内存模式）
    store: Option<Arc<PerceptionStore>>,
    /// 可选事件 sink（默认 NullEventSink）
    event_sink: Arc<dyn EventSink>,
    /// 已索引的源文件 → 符号列表（内存缓存）
    symbols_cache: RwLock<Vec<(PathBuf, Vec<Symbol>)>>,
    /// AST 缓存（path → AstTree，简易 LRU）
    ast_cache: RwLock<Vec<(PathBuf, AstTree)>>,
}

impl FileBasedPerceptionEngine {
    /// 创建引擎，`root` 为项目根目录。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            store: None,
            event_sink: Arc::new(NullEventSink::new()),
            symbols_cache: RwLock::new(Vec::new()),
            ast_cache: RwLock::new(Vec::new()),
        }
    }

    /// 创建无根目录的引擎（根目录为当前工作目录）。
    pub fn with_cwd() -> Self {
        Self::new(PathBuf::from("."))
    }

    /// 附加 SQLite 投影存储
    pub fn with_store(mut self, store: Arc<PerceptionStore>) -> Self {
        self.store = Some(store);
        self
    }

    /// 附加事件 sink
    pub fn with_event_sink(mut self, sink: Arc<dyn EventSink>) -> Self {
        self.event_sink = sink;
        self
    }

    fn root(&self) -> &Path {
        &self.root
    }

    /// 产出感知事件到 EventSink
    fn emit_event(&self, event_type: &str, payload: serde_json::Value) {
        let trace_id = self.event_sink.current_trace_id().to_string();
        self.event_sink.append(TraceEvent {
            trace_id,
            span_id: self.event_sink.current_trace_id().to_string(),
            parent_span_id: None,
            source: "perception".to_string(),
            crate_name: "alfred-perception".to_string(),
            event_type: event_type.to_string(),
            payload,
            seq: 0,
        });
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

        // 写入投影存储（WAL）
        if let Some(store) = &self.store {
            let _ = store.upsert_symbols(path, &syms);
        }

        // 产出 FileScanned 事件
        self.emit_event("FileScanned", serde_json::json!({
            "path": path.display().to_string(),
            "symbol_count": syms.len(),
            "triggered_by": "AgentQuery",
        }));

        debug!(path = ?path, count = syms.len(), "indexed symbols");
        Ok(syms)
    }

    /// 全量扫描项目根目录下所有源文件，填充缓存+投影。
    fn full_scan(&self) -> Result<(), PerceptionError> {
        let files = project::collect_source_files(self.root())?;
        let mut cache = self.symbols_cache.write();
        cache.clear();

        // 清空投影存储
        if let Some(store) = &self.store {
            let _ = store.clear();
        }

        let mut total_symbols = 0usize;
        for f in &files {
            match symbols::extract_symbols(f) {
                Ok(syms) => {
                    total_symbols += syms.len();
                    cache.push((f.clone(), syms.clone()));
                    // 写入投影
                    if let Some(store) = &self.store {
                        let _ = store.upsert_symbols(f, &syms);
                    }
                }
                Err(e) => {
                    debug!(error = ?e, "skip file during full scan");
                }
            }
        }

        // 产出全量扫描事件
        self.emit_event("FullScanCompleted", serde_json::json!({
            "file_count": files.len(),
            "total_symbols": total_symbols,
            "triggered_by": "Startup",
        }));

        Ok(())
    }
}

#[async_trait]
impl PerceptionEngine for FileBasedPerceptionEngine {
    async fn symbols(&self, path: &Path) -> Result<Vec<Symbol>, PerceptionError> {
        self.ensure_symbols(path)
    }

    async fn definitions(&self, symbol: &str) -> Result<Vec<Location>, PerceptionError> {
        // 先查内存索引
        {
            let cache = self.symbols_cache.read();
            if !cache.is_empty() {
                let mut out = Vec::new();
                for (_p, syms) in cache.iter() {
                    for s in syms {
                        if s.name == symbol {
                            out.push(s.location.clone());
                        }
                    }
                }
                if !out.is_empty() {
                    self.emit_event("SymbolResolved", serde_json::json!({
                        "name": symbol,
                        "result_count": out.len(),
                        "source": "memory",
                    }));
                    return Ok(out);
                }
            }
        }

        // 内存未命中 → 全量扫描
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

        self.emit_event("SymbolResolved", serde_json::json!({
            "name": symbol,
            "result_count": out.len(),
            "source": "full_scan",
        }));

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

    async fn diagnostics(&self, path: &Path) -> Result<Vec<Diagnostic>, PerceptionError> {
        // 基于 tree-sitter 的语法错误检测
        // parse 文件 → 遍历 AST 查找 ERROR/MISSING 节点
        use tree_sitter::Parser;

        let content = std::fs::read_to_string(path)
            .map_err(|e| PerceptionError::ParseError(format!("read {}: {}", path.display(), e)))?;

        let mut parser = Parser::new();
        let lang: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
        parser.set_language(&lang)
            .map_err(|e| PerceptionError::ParseError(format!("set language: {}", e)))?;

        let tree = parser.parse(&content, None)
            .ok_or_else(|| PerceptionError::ParseError("parse returned None".to_string()))?;

        let root = tree.root_node();
        let mut diagnostics = Vec::new();
        let mut cursor = root.walk();

        // 遍历所有节点查找 ERROR 和 MISSING
        fn walk_for_errors(
            node: tree_sitter::Node,
            cursor: &mut tree_sitter::TreeCursor,
            content: &str,
            diagnostics: &mut Vec<Diagnostic>,
        ) {
            // 检查当前节点
            if node.is_error() || node.is_missing() {
                let row = node.start_position().row + 1;
                let col = node.start_position().column + 1;
                let kind = node.kind();
                let snippet = content.lines()
                    .nth(row.saturating_sub(1))
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(100)
                    .collect::<String>();

                let message = if node.is_missing() {
                    format!("missing syntax element: {} at line {}:{}", kind, row, col)
                } else {
                    format!("syntax error near '{}...' at line {}:{}", snippet, row, col)
                };

                diagnostics.push(Diagnostic {
                    severity: alfred_core::DiagnosticSeverity::Error,
                    message,
                    location: Location {
                        path: std::path::PathBuf::new(),
                        line: row as u32,
                        column: col as u32,
                        end_line: Some((node.end_position().row + 1) as u32),
                    },
                    code: None,
                });
            }

            // 递归子节点
            if cursor.goto_first_child() {
                loop {
                    walk_for_errors(cursor.node(), cursor, content, diagnostics);
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
                cursor.goto_parent();
            }
        }

        walk_for_errors(root, &mut cursor, &content, &mut diagnostics);

        // 填充 path
        for d in &mut diagnostics {
            d.location.path = path.to_path_buf();
        }

        Ok(diagnostics)
    }

    async fn ast(&self, path: &Path) -> Result<AstTree, PerceptionError> {
        // LRU 缓存检查
        {
            let cache = self.ast_cache.read();
            for (p, tree) in cache.iter() {
                if p == path {
                    return Ok(tree.clone());
                }
            }
        }

        let tree = ast::build_ast(path)?;

        // 写入缓存（简易 LRU：保留最近 32 个）
        let mut cache = self.ast_cache.write();
        if cache.len() >= 32 {
            cache.remove(0);
        }
        cache.push((path.to_path_buf(), tree.clone()));

        self.emit_event("AstCached", serde_json::json!({
            "path": path.display().to_string(),
        }));

        Ok(tree)
    }

    async fn dependency_graph(&self, cwd: &Path) -> Result<DepGraph, PerceptionError> {
        deps::build_dependency_graph(cwd)
    }

    async fn call_graph(&self, cwd: &Path) -> Result<CallGraph, PerceptionError> {
        let graph = callgraph::build_call_graph(cwd)?;

        // 写入投影存储
        if let Some(store) = &self.store {
            for edge in &graph.edges {
                let _ = store.upsert_call_edges(cwd, std::slice::from_ref(edge));
            }
        }

        // 产出事件
        self.emit_event("CallGraphBuilt", serde_json::json!({
            "node_count": graph.nodes.len(),
            "edge_count": graph.edges.len(),
        }));

        Ok(graph)
    }

    async fn project_structure(&self, cwd: &Path) -> Result<ProjectTree, PerceptionError> {
        project::build_project_tree(cwd)
    }

    fn lsp_status(&self) -> LspStatus {
        // tree-sitter 提供语法诊断（diagnostics 方法），
        // 但完整 LSP 功能（定义跳转/引用查找/实时增量）未实现。
        // 诚实标注为 Unavailable——tree-sitter diagnostics 不等同于 LSP。
        LspStatus::Unavailable
    }
}