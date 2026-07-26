//! alfred-infra — 基础设施层
//!
//! Provider client (Anthropic SSE) + SessionStore (SQLite) + NetClient/NetScheduler

pub mod anthropic;
pub mod session_store;
pub mod net;

pub use anthropic::AnthropicProvider;
pub use session_store::SqliteSessionStore;
pub use net::{
    NetClient, NetScheduler, NetSchedulerConfig, NetRequest, NetResponse, NetPriority,
    NetPermit, ProtocolPreference, HttpMethod,
};