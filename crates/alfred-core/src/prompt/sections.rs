//! 内置 PromptSection 实现 — 从 presets/prompts/ 加载系统提示词 section
//!
//! 逐段复制自 cc/src/constants/prompts.ts 的 getSystemPrompt() 主路径
//! （非 CLAUDE_CODE_SIMPLE / 非 PROACTIVE 的默认分支），把字符串里的
//! "Claude Code" 替换成 "alfred"。section 内容直接取自 metacodes 的
//! system_prompt.zig 静态常量（已验证与 cc 一致）。
//!
//! 7 section 结构（与 cc/metacodes 完全对齐）：
//! INTRO → SYSTEM → DOING_TASKS → ACTIONS → USING_TOOLS → TONE → OUTPUT_EFFICIENCY
//!
//! 静态 section 用 include_str! 编译期嵌入。
//! 动态 section（ENV/MEMORY_RECALL/TASK_FRONTIER）运行时渲染。

use alfred_proto::CacheScope;

use crate::capability::Capabilities;
use crate::prompt::{PromptCtx, PromptSection};
use crate::session::Session;

// ── 静态 section（编译期嵌入，cache_scope = Global）──

const INTRO: &str = include_str!("../../../../presets/prompts/intro.md");
const SYSTEM: &str = include_str!("../../../../presets/prompts/role.md");
const DOING_TASKS: &str = include_str!("../../../../presets/prompts/doing_tasks.md");
const ACTIONS: &str = include_str!("../../../../presets/prompts/actions.md");
const USING_TOOLS: &str = include_str!("../../../../presets/prompts/using_tools.md");
const TONE: &str = include_str!("../../../../presets/prompts/tone.md");
const OUTPUT_EFFICIENCY: &str = include_str!("../../../../presets/prompts/output_efficiency.md");

/// INTRO section — agent 身份声明
pub struct IntroSection;
impl PromptSection for IntroSection {
    fn name(&self) -> &str { "intro" }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
    fn render(&self, _ctx: &PromptCtx) -> String { INTRO.to_string() }
    fn is_dynamic(&self) -> bool { false }
}

/// SYSTEM section — 系统行为约定（对应 cc getSimpleSystemSection）
pub struct SystemSection;
impl PromptSection for SystemSection {
    fn name(&self) -> &str { "system" }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
    fn render(&self, _ctx: &PromptCtx) -> String { SYSTEM.to_string() }
    fn is_dynamic(&self) -> bool { false }
}

/// DOING_TASKS section — 任务执行原则（对应 cc getSimpleDoingTasksSection）
pub struct DoingTasksSection;
impl PromptSection for DoingTasksSection {
    fn name(&self) -> &str { "doing_tasks" }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
    fn render(&self, _ctx: &PromptCtx) -> String { DOING_TASKS.to_string() }
    fn is_dynamic(&self) -> bool { false }
}

/// ACTIONS section — 危险操作确认（对应 cc getActionsSection "Executing actions with care"）
pub struct ActionsSection;
impl PromptSection for ActionsSection {
    fn name(&self) -> &str { "actions" }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
    fn render(&self, _ctx: &PromptCtx) -> String { ACTIONS.to_string() }
    fn is_dynamic(&self) -> bool { false }
}

/// USING_TOOLS section — 工具使用指导（对应 cc getUsingYourToolsSection）
pub struct UsingToolsSection;
impl PromptSection for UsingToolsSection {
    fn name(&self) -> &str { "using_tools" }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
    fn render(&self, _ctx: &PromptCtx) -> String { USING_TOOLS.to_string() }
    fn is_dynamic(&self) -> bool { false }
}

/// TONE section — 语气风格（对应 cc getSimpleToneAndStyleSection）
pub struct ToneSection;
impl PromptSection for ToneSection {
    fn name(&self) -> &str { "tone" }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
    fn render(&self, _ctx: &PromptCtx) -> String { TONE.to_string() }
    fn is_dynamic(&self) -> bool { false }
}

/// OUTPUT_EFFICIENCY section — 输出效率（对应 cc getOutputEfficiencySection）
pub struct OutputEfficiencySection;
impl PromptSection for OutputEfficiencySection {
    fn name(&self) -> &str { "output_efficiency" }
    fn cache_scope(&self) -> CacheScope { CacheScope::Global }
    fn render(&self, _ctx: &PromptCtx) -> String { OUTPUT_EFFICIENCY.to_string() }
    fn is_dynamic(&self) -> bool { false }
}

// ── 动态 section（运行时渲染，cache_scope = Session）──

/// ENV section — 工作目录/平台/日期/时区（对应 cc computeSimpleEnvInfo）
pub struct EnvSection;
impl PromptSection for EnvSection {
    fn name(&self) -> &str { "env" }
    fn cache_scope(&self) -> CacheScope { CacheScope::Session }
    fn render(&self, ctx: &PromptCtx) -> String {
        let cwd = ctx.caps.exec_env.cwd().display().to_string();
        let platform = format!("{:?}", ctx.caps.exec_env.platform());
        let now = chrono::Local::now();
        let date = now.format("%Y-%m-%d").to_string();
        let timezone = now.format("%:z").to_string();
        format!(
            "# Environment\nYou have been invoked in the following environment: \n - Primary working directory: {cwd}\n - Platform: {platform}\n - Date: {date}\n - Timezone: {timezone}\n"
        )
    }
    fn is_dynamic(&self) -> bool { true }
}

/// 注册全部内置 section 到 PromptRegistry
///
/// 顺序与 cc/metacodes 一致：INTRO → SYSTEM → DOING_TASKS → ACTIONS
/// → USING_TOOLS → TONE → OUTPUT_EFFICIENCY → ENV → MEMORY_CONTEXT
///
/// MEMORY_CONTEXT section 是动态占位：render 返回空字符串，
/// 实际内容由 AgentLoop.build_system_prompt() 通过 section_overrides 注入。
pub fn register_default_sections(registry: &crate::prompt::PromptRegistry) {
    registry.register(Box::new(IntroSection));
    registry.register(Box::new(SystemSection));
    registry.register(Box::new(DoingTasksSection));
    registry.register(Box::new(ActionsSection));
    registry.register(Box::new(UsingToolsSection));
    registry.register(Box::new(ToneSection));
    registry.register(Box::new(OutputEfficiencySection));
    registry.register(Box::new(EnvSection));
    registry.register(Box::new(MemoryContextSection));
}

/// MEMORY_CONTEXT section — 动态占位，内容由 AgentLoop 通过 override 注入
///
/// AgentLoop.build_system_prompt() 会将 load_project_memory + kg_scoped_recall
/// + task_frontier 的结果拼装为 memory_ctx 字符串，通过 PromptConfig.section_overrides
/// 注入到此 section。若无 override，render 返回空字符串（不产出内容）。
pub struct MemoryContextSection;
impl PromptSection for MemoryContextSection {
    fn name(&self) -> &str { "memory_context" }
    fn cache_scope(&self) -> CacheScope { CacheScope::None }
    fn render(&self, _ctx: &PromptCtx) -> String { String::new() }
    fn is_dynamic(&self) -> bool { true }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_intro_contains_alfred_identity() {
        // 静态 section 不需要 ctx，直接检查 include_str! 内容
        assert!(INTRO.contains("alfred"), "INTRO must mention alfred");
        assert!(INTRO.contains("software engineering tasks"));
    }

    #[test]
    fn test_system_section_has_markdown_header() {
        assert!(SYSTEM.starts_with("# System"));
        assert!(SYSTEM.contains("permission mode"));
        assert!(SYSTEM.contains("prompt injection"));
    }

    #[test]
    fn test_doing_tasks_section_has_markdown_header() {
        assert!(DOING_TASKS.starts_with("# Doing tasks"));
        assert!(DOING_TASKS.contains("security vulnerabilities"));
        assert!(DOING_TASKS.contains("speculative abstractions"));
    }

    #[test]
    fn test_actions_section_has_markdown_header() {
        assert!(ACTIONS.contains("# Executing actions with care"));
        assert!(ACTIONS.contains("rm -rf"));
        assert!(ACTIONS.contains("measure twice, cut once"));
    }

    #[test]
    fn test_using_tools_section_has_markdown_header() {
        assert!(USING_TOOLS.starts_with("# Using your tools"));
        assert!(USING_TOOLS.contains("Read instead of cat"));
        assert!(USING_TOOLS.contains("parallel"));
    }

    #[test]
    fn test_tone_section_has_markdown_header() {
        assert!(TONE.starts_with("# Tone and style"));
        assert!(TONE.contains("emojis"));
        assert!(TONE.contains("file_path:line_number"));
    }

    #[test]
    fn test_output_efficiency_section_has_markdown_header() {
        assert!(OUTPUT_EFFICIENCY.starts_with("# Output efficiency"));
        assert!(OUTPUT_EFFICIENCY.contains("Go straight to the point"));
        assert!(OUTPUT_EFFICIENCY.contains("extra concise"));
    }

    #[test]
    fn test_all_sections_registered() {
        let registry = crate::prompt::PromptRegistry::new();
        register_default_sections(&registry);
        let names = registry.section_names();
        assert!(names.contains(&"intro".to_string()));
        assert!(names.contains(&"system".to_string()));
        assert!(names.contains(&"doing_tasks".to_string()));
        assert!(names.contains(&"actions".to_string()));
        assert!(names.contains(&"using_tools".to_string()));
        assert!(names.contains(&"tone".to_string()));
        assert!(names.contains(&"output_efficiency".to_string()));
        assert!(names.contains(&"env".to_string()));
    }
}