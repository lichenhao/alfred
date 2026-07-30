//! 执行工具 — Bash / Agent / Task / Skill
//!
//! Bash 通过 `Capabilities.shell` 执行命令，Agent/Task/Skill 是编排工具（生成子任务）。

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use alfred_core::sandbox::CommandSpec;
use alfred_core::shell::ShellOpts;
use alfred_core::tool::Tool;
use alfred_proto::{
    AgentEvent, CacheScope, ContentBlock, PerceptionCategory, PermissionDecision,
    ToolDefinition, ToolError, ToolInput, ToolResult,
};

/// Bash 命令执行工具
pub struct BashTool {
    def: ToolDefinition,
}

impl BashTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Bash".to_string(),
                description: "Executes a shell command.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "command": {"type": "string", "description": "The command to execute"},
                        "timeout_ms": {"type": "integer"},
                        "cwd": {"type": "string"}
                    },
                    "required": ["command"]
                }),
            },
        }
    }
}

impl Default for BashTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for BashTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let command = input.input.get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing command".to_string()))?
            .to_string();

        // 解析命令为 CommandSpec（平台兼容：Windows 用 cmd /C，Unix 用 sh -c）
        let spec = if cfg!(windows) {
            CommandSpec {
                program: "cmd".to_string(),
                args: vec!["/C".to_string(), command.clone()],
            }
        } else {
            CommandSpec {
                program: "sh".to_string(),
                args: vec!["-c".to_string(), command.clone()],
            }
        };

        // sandbox 验证命令
        caps.sandbox.validate_command(&spec).await
            .map_err(|e| ToolError::PermissionDenied(format!("{:?}", e)))?;

        // 构建执行选项
        let mut opts = ShellOpts::default();
        if let Some(timeout) = input.input.get("timeout_ms").and_then(|v| v.as_u64()) {
            opts.timeout_ms = Some(timeout);
        }
        if let Some(cwd) = input.input.get("cwd").and_then(|v| v.as_str()) {
            opts.cwd = Some(std::path::PathBuf::from(cwd));
        }

        // 执行
        let output = caps.shell.execute(&spec, &opts).await
            .map_err(|e| ToolError::ExecutionFailed(format!("{:?}", e)))?;

        let text = format!(
            "exit_code: {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            output.exit_code, output.stdout, output.stderr
        );

        let is_error = output.exit_code != 0;

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(text)],
            is_error,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Ask
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Tactile }
    fn cache_scope(&self) -> CacheScope { CacheScope::None }
}

/// Agent 委派工具（生成子 agent 执行独立任务）
pub struct AgentTool {
    def: ToolDefinition,
    /// 子 agent 的 Provider（可选——无则返回任务描述）
    provider: Option<Arc<dyn alfred_core::Provider>>,
    /// 子 agent 的 ModelRouter（可选）
    router: Option<Arc<alfred_core::ModelRouter>>,
    /// 子 agent 的 PromptRegistry（可选）
    prompts: Option<Arc<alfred_core::PromptRegistry>>,
    /// 子 agent 的 ToolRegistry（可选——无则用空）
    tools: Option<Arc<alfred_core::ToolRegistry>>,
}

impl AgentTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Agent".to_string(),
                description: "Runs a high-level agent delegation for a bounded sub-task.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "description": {"type": "string"},
                        "prompt": {"type": "string"},
                        "model": {"type": "string", "enum": ["sonnet", "opus", "haiku"]},
                        "subagent_type": {"type": "string"}
                    },
                    "required": ["description", "prompt"]
                }),
            },
            provider: None,
            router: None,
            prompts: None,
            tools: None,
        }
    }

    /// 构造带依赖的 AgentTool（可实际 spawn 子 AgentLoop）
    pub fn new_with_deps(
        provider: Arc<dyn alfred_core::Provider>,
        router: Arc<alfred_core::ModelRouter>,
        prompts: Arc<alfred_core::PromptRegistry>,
        tools: Arc<alfred_core::ToolRegistry>,
    ) -> Self {
        let mut tool = Self::new();
        tool.provider = Some(provider);
        tool.router = Some(router);
        tool.prompts = Some(prompts);
        tool.tools = Some(tools);
        tool
    }
}

impl Default for AgentTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for AgentTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let description = input.input.get("description")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing description".to_string()))?;

        let prompt = input.input.get("prompt")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing prompt".to_string()))?;

        let model = input.input.get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("sonnet");

        // 如果有完整依赖，实际 spawn 子 AgentLoop
        if let (Some(provider), Some(router), Some(prompts)) = (&self.provider, &self.router, &self.prompts) {
            let tools = self.tools.clone().unwrap_or_else(|| Arc::new(alfred_core::ToolRegistry::new()));

            // 构建子 session
            use alfred_core::{Conversation, Session, SessionMode, injection};
            use alfred_proto::{SessionConfig, SessionId, Usage, ContentBlock, Message, Role};
            use tokio_util::sync::CancellationToken;

            let (steer_tx, steer_rx) = tokio::sync::mpsc::channel::<injection::SteerRequest>(1);
            let (fu_tx, fu_rx) = tokio::sync::mpsc::channel::<String>(1);
            let (nt_tx, nt_rx) = tokio::sync::mpsc::channel::<String>(1);
            let _ = (steer_tx, fu_tx, nt_tx);

            let sub_sess = Arc::new(parking_lot::RwLock::new(Session {
                id: SessionId::new(),
                conversation: Conversation {
                    messages: vec![Message {
                        role: Role::User,
                        content: vec![ContentBlock::Text(prompt.to_string())],
                        interrupted: false,
                        metadata: None,
                    }],
                    boundary: 0,
                    task_anchors: std::collections::HashSet::new(),
                },
                config: SessionConfig {
                    model: None, fallback_model: None, thinking_level: None,
                    max_iterations: 20, max_continuations: 3, cost_budget_usd: None,
                    acceptance_spec: None,
                },
                usage: Usage::zero(),
                permission_rules: vec![],
                active_tools: std::collections::HashSet::new(),
                task_dag_id: None,
                goal_ref: None,
                mode: SessionMode::Normal,
                injection: injection::InjectionChannels {
                    steer: steer_rx,
                    interrupt: CancellationToken::new(),
                    follow_up: fu_rx,
                    next_turn: nt_rx,
                    mode: injection::QueueMode::All,
                    steer_propagation: injection::SteerPropagation::None,
                },
                boundary: 0,
                created_at: chrono::Utc::now(),
                updated_at: chrono::Utc::now(),
            }));

            // 用父 caps 的 clone（共享 fs/shell/permission 等）
            let sub_caps = caps.clone_for_spawn();

            // UiSink：收集子 agent 的输出
            struct CollectingSink;
            #[async_trait]
            impl alfred_core::UiSink for CollectingSink {
                async fn emit(&self, _event: &AgentEvent) {}
                async fn interact(&self, _req: &alfred_proto::UiRequest) -> alfred_proto::UiResponse {
                    alfred_proto::UiResponse::Cancelled { reason: alfred_proto::CancelReason::Disconnected }
                }
            }
            let ui: Arc<dyn alfred_core::UiSink> = Arc::new(CollectingSink);

            let mut stream = alfred_core::AgentLoop::run_with_prompts(
                sub_sess, provider.clone(), tools, sub_caps, ui,
                router.clone(), alfred_core::LoopOptions::with_defaults(),
                prompts.clone(),
            );

            // 收集子 agent 输出
            let mut output = String::new();
            use futures::StreamExt;
            while let Some(result) = stream.next().await {
                match result {
                    Ok(envelope) => match envelope.payload {
                        alfred_proto::AgentEvent::MessageDelta { text } => output.push_str(&text),
                        alfred_proto::AgentEvent::Done { .. } => break,
                        alfred_proto::AgentEvent::Error { message, .. } => {
                            output.push_str(&format!("\n[error: {}]", message));
                            break;
                        }
                        _ => {}
                    },
                    Err(_) => break,
                }
            }

            let sub_session_id = uuid::Uuid::new_v4().to_string();
            return Ok(ToolResult {
                tool_use_id: input.tool_use_id,
                content: vec![ContentBlock::Text(format!(
                    "agent delegation completed: {}\n\n{}", description, output
                ))],
                is_error: false,
                tool_updates: vec![],
                metadata: Some(alfred_proto::ToolMetadata {
                    usage: None,
                    subagent_session_id: Some(sub_session_id),
                    large_result_ref: None,
                }),
            });
        }

        // 无依赖——返回任务描述（降级模式）
        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(format!(
                "agent delegation queued: {} (model: {})", description, model
            ))],
            is_error: false,
            tool_updates: vec![],
            metadata: Some(alfred_proto::ToolMetadata {
                usage: None,
                subagent_session_id: Some(uuid::Uuid::new_v4().to_string()),
                large_result_ref: None,
            }),
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// Task 管理工具（创建/更新/列出任务）
pub struct TaskTool {
    def: ToolDefinition,
}

impl TaskTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Task".to_string(),
                description: "Manages session tasks (create/update/list).".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "action": {"type": "string", "enum": ["create", "update", "list", "get"]},
                        "subject": {"type": "string"},
                        "description": {"type": "string"},
                        "task_id": {"type": "string"},
                        "status": {"type": "string", "enum": ["pending", "in_progress", "completed", "deleted"]}
                    },
                    "required": ["action"]
                }),
            },
        }
    }
}

impl Default for TaskTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for TaskTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let action = input.input.get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing action".to_string()))?;

        let text = match action {
            "create" => {
                let subject = input.input.get("subject")
                    .and_then(|v| v.as_str())
                    .unwrap_or("untitled");
                let description = input.input.get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                // 通过 TaskDAG 提交单步计划
                let plan = alfred_proto::ProposedPlan {
                    title: subject.to_string(),
                    steps: vec![alfred_proto::PlanStep {
                        text: if description.is_empty() {
                            subject.to_string()
                        } else {
                            format!("{}\n{}", subject, description)
                        },
                        deps: vec![],
                    }],
                    truncated: false,
                };
                match caps.memory.task_commit_dag(&plan).await {
                    Ok(committed) => {
                        format!("task created: {} (dag_id: {}, root_task: {})",
                            subject, committed.dag_id.as_str(), committed.root_task_id.as_str())
                    }
                    Err(e) => {
                        return Ok(ToolResult {
                            tool_use_id: input.tool_use_id,
                            content: vec![ContentBlock::Text(format!("task create failed: {:?}", e))],
                            is_error: true,
                            tool_updates: vec![],
                            metadata: None,
                        });
                    }
                }
            }
            "list" => {
                // 列出当前 session 的所有 DAG frontier
                let dag_id = input.input.get("dag_id")
                    .and_then(|v| v.as_str())
                    .map(|s| alfred_proto::DagId(s.to_string()))
                    .unwrap_or_else(alfred_proto::DagId::new);
                match caps.memory.task_frontier(&dag_id).await {
                    Ok(tasks) if tasks.is_empty() => {
                        format!("no tasks in dag {}", dag_id.as_str())
                    }
                    Ok(tasks) => {
                        let mut lines = format!("tasks in dag {} ({}):", dag_id.as_str(), tasks.len());
                        for t in &tasks {
                            lines.push_str(&format!("\n  - [{}] step={} status={:?}",
                                t.id.as_str(), t.step_index, t.status));
                        }
                        lines
                    }
                    Err(e) => format!("task list failed: {:?}", e),
                }
            }
            "update" => {
                let task_id = input.input.get("task_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ToolError::InvalidInput("missing task_id".to_string()))?;
                let status_str = input.input.get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("completed");
                let status = match status_str {
                    "pending" => alfred_proto::TaskStatus::Pending,
                    "in_progress" => alfred_proto::TaskStatus::Running,
                    "completed" => alfred_proto::TaskStatus::Done,
                    "deleted" => alfred_proto::TaskStatus::Skipped,
                    _ => return Err(ToolError::InvalidInput(format!("unknown status: {}", status_str))),
                };
                match caps.memory.task_update(&alfred_proto::TaskId(task_id.to_string()), status).await {
                    Ok(()) => format!("task {} updated to {:?}", task_id, status),
                    Err(e) => format!("task update failed: {:?}", e),
                }
            }
            "get" => {
                let task_id = input.input.get("task_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                // TaskDAG 没有 get_task 单点查询，用 frontier 列表过滤
                let dag_id = input.input.get("dag_id")
                    .and_then(|v| v.as_str())
                    .map(|s| alfred_proto::DagId(s.to_string()))
                    .unwrap_or_else(alfred_proto::DagId::new);
                match caps.memory.task_frontier(&dag_id).await {
                    Ok(tasks) => {
                        if let Some(t) = tasks.iter().find(|t| t.id.as_str() == task_id) {
                            format!("task {}: step={}, status={:?}, deps={:?}",
                                task_id, t.step_index, t.status, t.deps)
                        } else {
                            format!("task {} not found in dag {}", task_id, dag_id.as_str())
                        }
                    }
                    Err(e) => format!("task get failed: {:?}", e),
                }
            }
            _ => return Err(ToolError::InvalidInput(format!("unknown action: {}", action))),
        };

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(text)],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}
/// Skill 调用工具
pub struct SkillTool {
    def: ToolDefinition,
}

impl SkillTool {
    pub fn new() -> Self {
        Self {
            def: ToolDefinition {
                name: "Skill".to_string(),
                description: "Executes a skill within the main conversation.".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "skill": {"type": "string"},
                        "args": {"type": "string"}
                    },
                    "required": ["skill"]
                }),
            },
        }
    }
}

impl Default for SkillTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for SkillTool {
    fn def(&self) -> &ToolDefinition {
        &self.def
    }

    async fn call(&self, input: ToolInput, caps: &alfred_core::Capabilities) -> Result<ToolResult, ToolError> {
        let skill = input.input.get("skill")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ToolError::InvalidInput("missing skill".to_string()))?;
        let args = input.input.get("args")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        // 尝试从文件系统加载 skill 定义（SKILL.md）
        let cwd = caps.exec_env.cwd();
        let skill_paths = [
            cwd.join(format!(".alfred/skills/{}/SKILL.md", skill)),
            cwd.join(format!(".claude/skills/{}/SKILL.md", skill)),
            cwd.join(format!("skills/{}/SKILL.md", skill)),
        ];

        let mut skill_content = None;
        for path in &skill_paths {
            if let Ok(data) = caps.fs.read(path).await {
                skill_content = Some(String::from_utf8_lossy(&data).to_string());
                break;
            }
        }

        let output = match skill_content {
            Some(content) => {
                // 解析 frontmatter（YAML 元数据）
                let (frontmatter, body) = parse_skill_frontmatter(&content);

                let version = frontmatter.get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("1.0");
                let description = frontmatter.get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let commands = frontmatter.get("commands")
                    .and_then(|v| v.as_array())
                    .map(|arr| arr.len())
                    .unwrap_or(0);

                // 检查是否有关联脚本（frontmatter 中声明的 commands）
                let has_scripts = commands > 0;

                let header = format!(
                    "# Skill: {} (v{})\n{}\n",
                    skill,
                    version,
                    if description.is_empty() { String::new() } else { format!("{}\n", description) }
                );

                let script_info = if has_scripts {
                    format!("\n--- {} command(s) defined in frontmatter ---\n", commands)
                } else {
                    String::new()
                };

                if !args.is_empty() {
                    format!("{}{}\n--- Args: {} ---\n\n{}", header, script_info, args, body)
                } else {
                    format!("{}{}\n\n{}", header, script_info, body)
                }
            }
            None => {
                format!("skill '{}' not found. Searched in: {}\nargs: {}", skill,
                    skill_paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "),
                    args)
            }
        };

        Ok(ToolResult {
            tool_use_id: input.tool_use_id,
            content: vec![ContentBlock::Text(output)],
            is_error: false,
            tool_updates: vec![],
            metadata: None,
        })
    }

    async fn check_permission(
        &self,
        _input: &ToolInput,
        _caps: &alfred_core::Capabilities,
    ) -> PermissionDecision {
        PermissionDecision::Allow
    }

    fn is_read_only(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Extension }
}

/// 解析 SKILL.md frontmatter（`---` 分隔的 YAML 头部）
fn parse_skill_frontmatter(content: &str) -> (serde_json::Value, String) {
    if !content.starts_with("---\n") && !content.starts_with("---\r\n") {
        return (serde_json::Value::Object(serde_json::Map::new()), content.to_string());
    }
    let rest = &content[4..];
    let end = rest.find("\n---").or_else(|| rest.find("\r\n---"));
    if let Some(end_idx) = end {
        let yaml_str = &rest[..end_idx];
        let body_start = end_idx + 4;
        let body = if body_start < rest.len() {
            rest[body_start..].trim_start_matches('\n').trim_start_matches('\r').to_string()
        } else { String::new() };
        let mut map = serde_json::Map::new();
        for line in yaml_str.lines() {
            if let Some((key, value)) = line.split_once(':') {
                let key = key.trim();
                let value = value.trim();
                if !key.is_empty() {
                    if value.starts_with('[') {
                        if let Ok(arr) = serde_json::from_str::<serde_json::Value>(value) {
                            map.insert(key.to_string(), arr);
                            continue;
                        }
                    }
                    map.insert(key.to_string(), serde_json::Value::String(value.to_string()));
                }
            }
        }
        (serde_json::Value::Object(map), body)
    } else {
        (serde_json::Value::Object(serde_json::Map::new()), content.to_string())
    }
}