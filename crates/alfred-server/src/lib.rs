//! alfred-server — HTTP/SSE 服务化层
//!
//! axum 路由 + ServerUiSink + 多租户 session 管理

pub mod router;
pub mod ui_sink;
pub mod session_mgr;
pub mod engine;

pub use router::{create_router, AppState};
pub use ui_sink::ServerUiSink;
pub use session_mgr::SessionManager;
pub use engine::EngineHandle;