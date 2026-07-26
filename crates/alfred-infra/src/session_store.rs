//! SqliteSessionStore — SQLite 持久化 SessionStore
//!
//! 使用 rusqlite 存储 Session，bincode 序列化。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use chrono::Utc;

use alfred_core::session::{Session, SessionFilter, SessionStore};
use alfred_proto::{
    SessionError, SessionId, SessionMeta, SessionMode, SessionModeSnapshot,
};

/// SQLite SessionStore
pub struct SqliteSessionStore {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteSessionStore {
    pub fn open(path: &Path) -> Result<Self, SessionError> {
        let conn = Connection::open(path)
            .map_err(|e| SessionError::IoError(e.to_string()))?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                data BLOB NOT NULL,
                title TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                mode TEXT NOT NULL,
                message_count INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_sessions_updated ON sessions(updated_at DESC);
            CREATE INDEX IF NOT EXISTS idx_sessions_mode ON sessions(mode);",
        )
        .map_err(|e| SessionError::IoError(e.to_string()))?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn in_memory() -> Result<Self, SessionError> {
        let conn = Connection::open_in_memory()
            .map_err(|e| SessionError::IoError(e.to_string()))?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                data BLOB NOT NULL,
                title TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                mode TEXT NOT NULL,
                message_count INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL
            );",
        )
        .map_err(|e| SessionError::IoError(e.to_string()))?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn mode_snapshot(mode: &SessionMode) -> SessionModeSnapshot {
        match mode {
            SessionMode::Normal => SessionModeSnapshot::Normal,
            SessionMode::Plan { .. } => SessionModeSnapshot::Plan,
            SessionMode::Suspended(_) => SessionModeSnapshot::Suspended,
        }
    }

    fn mode_str(snapshot: &SessionModeSnapshot) -> &'static str {
        match snapshot {
            SessionModeSnapshot::Normal => "normal",
            SessionModeSnapshot::Plan => "plan",
            SessionModeSnapshot::Suspended => "suspended",
        }
    }

    fn parse_mode_str(s: &str) -> SessionModeSnapshot {
        match s {
            "plan" => SessionModeSnapshot::Plan,
            "suspended" => SessionModeSnapshot::Suspended,
            _ => SessionModeSnapshot::Normal,
        }
    }
}

#[async_trait]
impl SessionStore for SqliteSessionStore {
    async fn load(&self, id: &SessionId) -> Result<Session, SessionError> {
        let conn = self.conn.lock();
        let result: Result<Vec<u8>, rusqlite::Error> = conn
            .query_row(
                "SELECT data FROM sessions WHERE id = ?1",
                params![id.as_str()],
                |row| row.get(0),
            );

        match result {
            Ok(data) => {
                // 反序列化 SerializableSession → Session
                let (serializable, _): (alfred_core::session::SerializableSession, usize) =
                    bincode::serde::decode_from_slice(&data, bincode::config::standard())
                        .map_err(|e| SessionError::Corrupted(e.to_string()))?;
                Ok(serializable.to_session())
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                Err(SessionError::NotFound(id.clone()))
            }
            Err(e) => Err(SessionError::IoError(e.to_string())),
        }
    }

    async fn save(&self, sess: &Session) -> Result<(), SessionError> {
        // 简化：序列化 session 的可序列化部分
        // 完整实现需要 SerializableSession 中间类型
        let conn = self.conn.lock();

        let mode = Self::mode_snapshot(&sess.mode);
        let mode_str = Self::mode_str(&mode);
        let now = Utc::now().to_rfc3339();
        let message_count = sess.conversation.messages.len() as i64;
        let total_tokens = sess.usage.total_tokens() as i64;
        let title = sess.conversation.messages.first()
            .and_then(|m| m.content.first())
            .map(|c| match c {
                alfred_proto::ContentBlock::Text(t) => t.chars().take(80).collect(),
                _ => "Untitled".to_string(),
            })
            .unwrap_or_else(|| "Untitled".to_string());

        // 序列化 SerializableSession
        let serializable = alfred_core::session::SerializableSession::from_session(sess);
        let data = bincode::serde::encode_to_vec(&serializable, bincode::config::standard())
            .map_err(|e| SessionError::Corrupted(e.to_string()))?;

        conn.execute(
            "INSERT OR REPLACE INTO sessions (id, data, title, created_at, updated_at, mode, message_count, total_tokens)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                sess.id.as_str(),
                data,
                title,
                sess.created_at.to_rfc3339(),
                now,
                mode_str,
                message_count,
                total_tokens,
            ],
        )
        .map_err(|e| SessionError::IoError(e.to_string()))?;

        Ok(())
    }

    async fn list(&self, filter: &SessionFilter) -> Result<Vec<SessionMeta>, SessionError> {
        let conn = self.conn.lock();

        let mut sql = String::from(
            "SELECT id, title, created_at, updated_at, mode, message_count, total_tokens FROM sessions",
        );
        let mut conditions = Vec::new();
        let mut params_vec: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        if let Some(mode) = &filter.mode {
            conditions.push(format!("mode = ?{}", params_vec.len() + 1));
            params_vec.push(Box::new(Self::mode_str(mode).to_string()));
        }
        if let Some(since) = &filter.since {
            conditions.push(format!("updated_at >= ?{}", params_vec.len() + 1));
            params_vec.push(Box::new(since.to_rfc3339()));
        }

        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }
        sql.push_str(" ORDER BY updated_at DESC");

        if let Some(limit) = filter.limit {
            sql.push_str(&format!(" LIMIT {}", limit));
        }

        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| SessionError::IoError(e.to_string()))?;

        let params_refs: Vec<&dyn rusqlite::ToSql> =
            params_vec.iter().map(|p| p.as_ref()).collect();

        let rows = stmt
            .query_map(params_refs.as_slice(), |row| {
                let id: String = row.get(0)?;
                let title: String = row.get(1)?;
                let created_at: String = row.get(2)?;
                let updated_at: String = row.get(3)?;
                let mode: String = row.get(4)?;
                let message_count: i64 = row.get(5)?;
                let total_tokens: i64 = row.get(6)?;

                Ok(SessionMeta {
                    id: SessionId(id),
                    title,
                    created_at: chrono::DateTime::parse_from_rfc3339(&created_at)
                        .map(|d| d.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now()),
                    updated_at: chrono::DateTime::parse_from_rfc3339(&updated_at)
                        .map(|d| d.with_timezone(&Utc))
                        .unwrap_or_else(|_| Utc::now()),
                    mode: Self::parse_mode_str(&mode),
                    message_count: message_count as usize,
                    total_tokens: total_tokens as u64,
                })
            })
            .map_err(|e| SessionError::IoError(e.to_string()))?;

        let mut metas = Vec::new();
        for row in rows {
            metas.push(row.map_err(|e| SessionError::IoError(e.to_string()))?);
        }

        Ok(metas)
    }

    async fn delete(&self, id: &SessionId) -> Result<(), SessionError> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM sessions WHERE id = ?1",
            params![id.as_str()],
        )
        .map_err(|e| SessionError::IoError(e.to_string()))?;
        Ok(())
    }
}