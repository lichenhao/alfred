//! PerceptionStore — SQLite 投影层 + 内存索引
//!
//! 借鉴 P-13 设计：事件 log 是真相源（通过 EventSink），状态表降级为投影，
//! 内存是投影的缓存。每次扫描产出事件并先落盘（WAL），再更新投影+内存。
//!
//! 投影表：
//! - symbols: name → location 倒排
//! - call_edges: caller → callee 邻接表
//! - dep_edges: 依赖边

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use rusqlite::{params, Connection};

use alfred_core::{CallEdge, Location, Symbol};
use alfred_proto::PerceptionError;

/// 感知数据存储（SQLite 投影 + 内存索引）
pub struct PerceptionStore {
    conn: Arc<Mutex<Connection>>,
    /// 内存索引：symbol name → locations（查询走内存 O(1)）
    symbol_index: Mutex<Vec<(PathBuf, Vec<Symbol>)>>,
}

impl PerceptionStore {
    /// 打开/创建 SQLite 投影数据库
    pub fn open(path: &Path) -> Result<Self, PerceptionError> {
        let conn = Connection::open(path)
            .map_err(|e| PerceptionError::ParseError(format!("open store: {}", e)))?;
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            symbol_index: Mutex::new(Vec::new()),
        })
    }

    /// 内存数据库（测试用）
    pub fn in_memory() -> Result<Self, PerceptionError> {
        let conn = Connection::open_in_memory()
            .map_err(|e| PerceptionError::ParseError(format!("open in-memory: {}", e)))?;
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            symbol_index: Mutex::new(Vec::new()),
        })
    }

    fn init_schema(conn: &Connection) -> Result<(), PerceptionError> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;

             CREATE TABLE IF NOT EXISTS symbols (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 path TEXT NOT NULL,
                 line INTEGER NOT NULL,
                 column INTEGER NOT NULL,
                 end_line INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_symbols_name ON symbols(name);
             CREATE INDEX IF NOT EXISTS idx_symbols_path ON symbols(path);

             CREATE TABLE IF NOT EXISTS call_edges (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 caller TEXT NOT NULL,
                 callee TEXT NOT NULL,
                 path TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_call_edges_caller ON call_edges(caller);
             CREATE INDEX IF NOT EXISTS idx_call_edges_callee ON call_edges(callee);

             CREATE TABLE IF NOT EXISTS dep_edges (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 from_path TEXT NOT NULL,
                 to_path TEXT NOT NULL,
                 kind TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_dep_edges_from ON dep_edges(from_path);",
        )
        .map_err(|e| PerceptionError::ParseError(format!("init schema: {}", e)))?;
        Ok(())
    }

    /// 写入符号（替换该路径的旧符号）
    pub fn upsert_symbols(&self, path: &Path, symbols: &[Symbol]) -> Result<(), PerceptionError> {
        let conn = self.conn.lock();
        // 先删除该路径的旧符号
        conn.execute(
            "DELETE FROM symbols WHERE path = ?",
            params![path.display().to_string()],
        )
        .map_err(|e| PerceptionError::ParseError(e.to_string()))?;

        // 插入新符号
        for sym in symbols {
            conn.execute(
                "INSERT INTO symbols (name, kind, path, line, column, end_line) VALUES (?, ?, ?, ?, ?, ?)",
                params![
                    sym.name,
                    format!("{:?}", sym.kind),
                    sym.location.path.display().to_string(),
                    sym.location.line,
                    sym.location.column,
                    sym.location.end_line,
                ],
            )
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?;
        }

        // 更新内存索引
        let mut idx = self.symbol_index.lock();
        idx.retain(|(p, _)| p != path);
        idx.push((path.to_path_buf(), symbols.to_vec()));

        Ok(())
    }

    /// 写入调用边（替换该路径的旧边）
    pub fn upsert_call_edges(
        &self,
        path: &Path,
        edges: &[CallEdge],
    ) -> Result<(), PerceptionError> {
        let conn = self.conn.lock();
        // 先删除该路径的旧边
        conn.execute(
            "DELETE FROM call_edges WHERE path = ?",
            params![path.display().to_string()],
        )
        .map_err(|e| PerceptionError::ParseError(e.to_string()))?;

        for edge in edges {
            conn.execute(
                "INSERT INTO call_edges (caller, callee, path) VALUES (?, ?, ?)",
                params![edge.caller, edge.callee, path.display().to_string()],
            )
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?;
        }
        Ok(())
    }

    /// 查询符号定义（从内存索引）
    pub fn lookup_definitions(&self, name: &str) -> Vec<Location> {
        let idx = self.symbol_index.lock();
        let mut out = Vec::new();
        for (_path, symbols) in idx.iter() {
            for sym in symbols {
                if sym.name == name {
                    out.push(sym.location.clone());
                }
            }
        }
        out
    }

    /// 从 SQLite 恢复全部符号到内存索引（冷启动恢复）
    pub fn restore_to_memory(&self) -> Result<usize, PerceptionError> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT name, kind, path, line, column, end_line FROM symbols")
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?;

        let rows: Vec<(String, String, String, u32, u32, Option<u32>)> = stmt
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?
            .filter_map(|r| r.ok())
            .collect();

        // 按 path 分组
        let mut by_path: std::collections::HashMap<PathBuf, Vec<Symbol>> = std::collections::HashMap::new();
        for (name, kind_str, path_str, line, col, end_line) in rows {
            let path = PathBuf::from(&path_str);
            let sym = Symbol {
                name,
                kind: parse_symbol_kind(&kind_str),
                location: Location {
                    path: path.clone(),
                    line,
                    column: col,
                    end_line,
                },
            };
            by_path.entry(path).or_default().push(sym);
        }

        let mut idx = self.symbol_index.lock();
        idx.clear();
        let count = by_path.len();
        for (path, symbols) in by_path {
            idx.push((path, symbols));
        }

        Ok(count)
    }

    /// 加载所有调用边
    pub fn load_call_edges(&self) -> Result<Vec<CallEdge>, PerceptionError> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT caller, callee FROM call_edges")
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?;
        let edges: Vec<CallEdge> = stmt
            .query_map([], |row| {
                Ok(CallEdge {
                    caller: row.get(0)?,
                    callee: row.get(1)?,
                })
            })
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?
            .filter_map(|r| r.ok())
            .collect();
        Ok(edges)
    }

    /// 清空所有投影（用于全量重建）
    pub fn clear(&self) -> Result<(), PerceptionError> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM symbols", [])
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?;
        conn.execute("DELETE FROM call_edges", [])
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?;
        conn.execute("DELETE FROM dep_edges", [])
            .map_err(|e| PerceptionError::ParseError(e.to_string()))?;
        self.symbol_index.lock().clear();
        Ok(())
    }
}

/// 从字符串恢复 SymbolKind（与 `format!("{:?}", kind)` 对应）
fn parse_symbol_kind(s: &str) -> alfred_core::SymbolKind {
    use alfred_core::SymbolKind;
    match s {
        "Function" => SymbolKind::Function,
        "Struct" => SymbolKind::Struct,
        "Enum" => SymbolKind::Enum,
        "Trait" => SymbolKind::Trait,
        "Module" => SymbolKind::Module,
        "Constant" => SymbolKind::Constant,
        "TypeAlias" => SymbolKind::TypeAlias,
        "Macro" => SymbolKind::Macro,
        _ => SymbolKind::Function, // 未知类型降级为 Function（最常见）
    }
}