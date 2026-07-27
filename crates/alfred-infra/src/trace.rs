//! SqliteEventLog — SQLite WAL 模式事件溯源实现
//!
//! append-only 事件 log，WAL 语义：写入成功后才执行业务逻辑。
//! 数据恢复不由本模块负责（由各 crate 的 SQLite 状态表保证）。

use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use rusqlite::{params, Connection};

use alfred_core::{EventSink, EventSource, SpanContext, TraceEvent};

/// SQLite 事件 log（WAL 模式）
pub struct SqliteEventLog {
    conn: Arc<Mutex<Connection>>,
    trace_id: String,
    seq: Arc<std::sync::atomic::AtomicU64>,
}

impl SqliteEventLog {
    pub fn open(path: &Path, trace_id: String) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| e.to_string())?;

        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;

             CREATE TABLE IF NOT EXISTS events (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 timestamp TEXT NOT NULL,
                 trace_id TEXT NOT NULL,
                 span_id TEXT NOT NULL,
                 parent_span_id TEXT,
                 source TEXT NOT NULL,
                 crate TEXT NOT NULL,
                 event_type TEXT NOT NULL,
                 payload TEXT NOT NULL,
                 seq INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_events_trace ON events(trace_id, seq);
             CREATE INDEX IF NOT EXISTS idx_events_type ON events(event_type);
             CREATE INDEX IF NOT EXISTS idx_events_span ON events(span_id);
             CREATE INDEX IF NOT EXISTS idx_events_time ON events(timestamp);

             CREATE TABLE IF NOT EXISTS snapshots (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 trace_id TEXT NOT NULL,
                 timestamp TEXT NOT NULL,
                 crate TEXT NOT NULL,
                 state_json TEXT NOT NULL
             );",
        )
        .map_err(|e| e.to_string())?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            trace_id,
            seq: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        })
    }

    pub fn in_memory(trace_id: String) -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS events (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 timestamp TEXT NOT NULL,
                 trace_id TEXT NOT NULL,
                 span_id TEXT NOT NULL,
                 parent_span_id TEXT,
                 source TEXT NOT NULL,
                 crate TEXT NOT NULL,
                 event_type TEXT NOT NULL,
                 payload TEXT NOT NULL,
                 seq INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_events_trace ON events(trace_id, seq);
             CREATE INDEX IF NOT EXISTS idx_events_type ON events(event_type);
             CREATE INDEX IF NOT EXISTS idx_events_span ON events(span_id);

             CREATE TABLE IF NOT EXISTS snapshots (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 trace_id TEXT NOT NULL,
                 timestamp TEXT NOT NULL,
                 crate TEXT NOT NULL,
                 state_json TEXT NOT NULL
             );",
        )
        .map_err(|e| e.to_string())?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            trace_id,
            seq: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        })
    }

    /// 查询指定 trace 的所有事件（按 seq 排序）
    pub fn load_trace(&self, trace_id: &str) -> Result<Vec<TraceEvent>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT trace_id, span_id, parent_span_id, source, crate, event_type, payload, seq
                 FROM events WHERE trace_id = ? ORDER BY seq ASC",
            )
            .map_err(|e| e.to_string())?;

        let rows: Vec<TraceEvent> = stmt
            .query_map(params![trace_id], |row| {
                let payload_str: String = row.get(6)?;
                let payload: serde_json::Value =
                    serde_json::from_str(&payload_str).unwrap_or(serde_json::Value::Null);
                Ok(TraceEvent {
                    trace_id: row.get(0)?,
                    span_id: row.get(1)?,
                    parent_span_id: row.get(2)?,
                    source: row.get(3)?,
                    crate_name: row.get(4)?,
                    event_type: row.get(5)?,
                    payload,
                    seq: row.get(7)?,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();

        Ok(rows)
    }

    /// 查询所有事件（按 seq 排序，跨 trace）
    pub fn load_all(&self) -> Result<Vec<TraceEvent>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT trace_id, span_id, parent_span_id, source, crate, event_type, payload, seq
                 FROM events ORDER BY id ASC",
            )
            .map_err(|e| e.to_string())?;

        let rows: Vec<TraceEvent> = stmt
            .query_map([], |row| {
                let payload_str: String = row.get(6)?;
                let payload: serde_json::Value =
                    serde_json::from_str(&payload_str).unwrap_or(serde_json::Value::Null);
                Ok(TraceEvent {
                    trace_id: row.get(0)?,
                    span_id: row.get(1)?,
                    parent_span_id: row.get(2)?,
                    source: row.get(3)?,
                    crate_name: row.get(4)?,
                    event_type: row.get(5)?,
                    payload,
                    seq: row.get(7)?,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();

        Ok(rows)
    }

    /// 保存快照
    pub fn save_snapshot(&self, trace_id: &str, crate_name: &str, state_json: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO snapshots (trace_id, timestamp, crate, state_json) VALUES (?, ?, ?, ?)",
            params![trace_id, chrono::Utc::now().to_rfc3339(), crate_name, state_json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}

impl EventSink for SqliteEventLog {
    fn append(&self, event: TraceEvent) {
        let conn = self.conn.lock();
        let timestamp = chrono::Utc::now().to_rfc3339();
        let payload_str = serde_json::to_string(&event.payload).unwrap_or_default();
        let _ = conn.execute(
            "INSERT INTO events (timestamp, trace_id, span_id, parent_span_id, source, crate, event_type, payload, seq)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                timestamp,
                event.trace_id,
                event.span_id,
                event.parent_span_id,
                event.source,
                event.crate_name,
                event.event_type,
                payload_str,
                event.seq
            ],
        );
    }

    fn enter_span(&self, _span: SpanContext) -> String {
        uuid::Uuid::new_v4().to_string()
    }

    fn exit_span(&self, _span_id: &str) {}

    fn current_trace_id(&self) -> &str {
        &self.trace_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sqlite_event_log_roundtrip() {
        let log = SqliteEventLog::in_memory("trace-1".to_string()).unwrap();

        let event = TraceEvent {
            trace_id: "trace-1".to_string(),
            span_id: "span-1".to_string(),
            parent_span_id: None,
            source: "agent_loop".to_string(),
            crate_name: "alfred-core".to_string(),
            event_type: "LoopStarted".to_string(),
            payload: serde_json::json!({"turn": 1}),
            seq: 1,
        };
        log.append(event);

        let events = log.load_trace("trace-1").unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, "LoopStarted");
        assert_eq!(events[0].trace_id, "trace-1");
        assert_eq!(events[0].source, "agent_loop");
    }

    #[test]
    fn test_sqlite_event_log_multiple() {
        let log = SqliteEventLog::in_memory("trace-2".to_string()).unwrap();

        for i in 0..5 {
            log.append(TraceEvent {
                trace_id: "trace-2".to_string(),
                span_id: format!("span-{}", i),
                parent_span_id: if i > 0 { Some(format!("span-{}", i - 1)) } else { None },
                source: "agent_loop".to_string(),
                crate_name: "alfred-core".to_string(),
                event_type: "ContinuePointAdvanced".to_string(),
                payload: serde_json::json!({"seq": i}),
                seq: i,
            });
        }

        let events = log.load_trace("trace-2").unwrap();
        assert_eq!(events.len(), 5);
        // 按 seq 排序
        assert_eq!(events[0].seq, 0);
        assert_eq!(events[4].seq, 4);
        assert!(events[0].parent_span_id.is_none());
        assert!(events[1].parent_span_id.is_some());
    }

    #[test]
    fn test_snapshot_save() {
        let log = SqliteEventLog::in_memory("trace-3".to_string()).unwrap();
        log.save_snapshot("trace-3", "alfred-memory", r#"{"entities": 42}"#).unwrap();
        // 不 panic 即可
    }
}