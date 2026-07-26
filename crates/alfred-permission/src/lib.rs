//! alfred-permission — `PermissionEngine` 默认实现
//!
//! 设计要点（参照 ARCHITECTURE §6.6 + metacodes-extract §6）：
//! - **deny-first**：任一 deny 规则匹配即 `Deny`，优先于 allow 评估。
//! - **always_allow 持久化**：当 `PermissionResponse.action = AlwaysAllow` 且
//!   `remember = true` 时，调用方通过 `add_rule` 写入一条 `Allow` 规则，
//!   后续匹配命中即直接 `Allow`。
//! - **protected paths**：关键路径（`~/.ssh`、`/etc`、Windows 系统目录等）
//!   默认 `Deny`，无论用户规则如何配置（最高优先级硬门）。
//! - **规则优先级**：高优先级规则先匹配，first-match-wins。`add_rule` 追加的
//!   always_allow 规则优先级低于硬门但高于普通规则。
//! - **规则匹配**：
//!   - `Read` / `Write` → glob pattern 匹配路径
//!   - `Exec` → 命令前缀匹配（`npm run:*` 风格，`:*` 作为通配后缀）
//!   - `Net` → 域名匹配（精确或 `*.example.com` 后缀通配）
//!   - `Mcp` → 工具名匹配（`mcp__server__tool` 精确或前缀）
//!
//! fail-safe：未匹配任何规则且非交互场景返回 `Deny`（不弹窗）。

pub mod glob;
pub mod matcher;
pub mod protected;
pub mod engine;

#[cfg(test)]
mod test_support;

pub use engine::DefaultPermissionEngine;
pub use protected::ProtectedPaths;