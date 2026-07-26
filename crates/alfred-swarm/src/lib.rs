//! alfred-swarm — 军团编排
//!
//! GoalCommander → Officer → Soldier 分层编排 + SharedBattlefield 共享状态

pub mod battlefield;
pub mod agent;
pub mod commander;
pub mod lease;

pub use battlefield::{SharedBattlefield, SharedMessage, MessageVisibility, AgentId, ArtifactId, ResourceId};
pub use agent::{SwarmAgent, AgentRole, AgentState, SwarmStrategy};
pub use commander::{GoalCommander, GoalSpec, GoalResult};
pub use lease::{Lease, LeaseManager};