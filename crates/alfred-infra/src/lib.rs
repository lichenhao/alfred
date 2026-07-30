//! alfred-infra — 基础设施层
//!
//! Provider client (Anthropic SSE) + SessionStore (SQLite) + NetClient/NetScheduler + EventLog (SQLite)

pub mod anthropic;
pub mod session_store;
pub mod net;
pub mod trace;

pub use anthropic::{AnthropicProvider, AuthMode};
pub use session_store::SqliteSessionStore;
pub use trace::SqliteEventLog;
pub use net::{
    NetClient, NetScheduler, NetSchedulerConfig, NetRequest, NetResponse, NetPriority,
    NetPermit, ProtocolPreference, HttpMethod,
};