//! alfred-eval — 黑盒评测框架
//!
//! 通过子进程调用 `alfred` CLI 二进制（项目构建产出物），
//! 从 `~/.alfred/config.toml` 读取本地 LLM 配置，
//! 驱动真实 LLM 自主决策工具调用。
//! 验证方式：工作目录文件 + stdout 输出，纯黑盒，不检查内部状态。
//!
//! 配置文件格式（~/.alfred/config.toml，不提交到仓库）:
//! ```toml
//! [llm]
//! base_url = "https://napi.metask-ai.com"
//! model = "glm-5.2"
//! auth_mode = "bearer"
//! token_env = "ALFRED_LLM_TOKEN"
//! profile_id = "411"
//! ```

pub mod config;
pub mod harness;