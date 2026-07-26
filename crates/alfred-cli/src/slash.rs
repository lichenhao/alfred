//! Slash 命令解析
//!
//! 支持 /help, /model, /continue, /sessions, /extensions 等

use std::collections::HashMap;

/// Slash 命令
#[derive(Debug, Clone, PartialEq)]
pub struct SlashCommand {
    pub name: String,
    pub args: Vec<String>,
}

/// 解析 slash 命令
pub fn parse_slash_command(input: &str) -> Option<SlashCommand> {
    let input = input.trim();
    if !input.starts_with('/') {
        return None;
    }

    let parts: Vec<&str> = input[1..].split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }

    Some(SlashCommand {
        name: parts[0].to_string(),
        args: parts[1..].iter().map(|s| s.to_string()).collect(),
    })
}

/// 已知的 slash 命令
pub fn known_commands() -> HashMap<String, String> {
    let mut cmds = HashMap::new();
    cmds.insert("help".to_string(), "显示帮助信息".to_string());
    cmds.insert("model".to_string(), "切换模型: /model <name>".to_string());
    cmds.insert("continue".to_string(), "继续 session: /continue [session_id]".to_string());
    cmds.insert("resume".to_string(), "恢复 session: /resume <session_id>".to_string());
    cmds.insert("sessions".to_string(), "列出所有 sessions".to_string());
    cmds.insert("extensions".to_string(), "插件管理: /extensions [list|load|unload]".to_string());
    cmds.insert("cancel".to_string(), "取消当前操作".to_string());
    cmds.insert("compact".to_string(), "压缩对话上下文".to_string());
    cmds.insert("cost".to_string(), "显示当前 session 的 token 使用统计".to_string());
    cmds.insert("status".to_string(), "显示当前 session 状态".to_string());
    cmds
}

/// 执行 slash 命令（返回输出文本）
pub fn execute_slash_command(cmd: &SlashCommand) -> String {
    match cmd.name.as_str() {
        "help" => {
            let cmds = known_commands();
            let mut output = "可用命令:\n".to_string();
            let mut sorted: Vec<_> = cmds.iter().collect();
            sorted.sort_by_key(|(k, _)| k.as_str());
            for (name, desc) in sorted {
                output.push_str(&format!("  /{} — {}\n", name, desc));
            }
            output
        }
        "model" => {
            if cmd.args.is_empty() {
                "当前模型: sonnet (用 /model <name> 切换)".to_string()
            } else {
                format!("模型切换到: {}", cmd.args[0])
            }
        }
        "sessions" => "session 列表:\n  (无活跃 session)".to_string(),
        "status" => "session 状态: idle".to_string(),
        "cost" => "token 使用: 0 input, 0 output, $0.00".to_string(),
        "compact" => "上下文已压缩".to_string(),
        "cancel" => "操作已取消".to_string(),
        "extensions" => {
            if cmd.args.is_empty() {
                "用法: /extensions [list|load <path>|unload <name>]".to_string()
            } else {
                format!("extensions {} {:?}", cmd.args[0], &cmd.args[1..])
            }
        }
        _ => format!("未知命令: /{}（输入 /help 查看可用命令）", cmd.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_simple_command() {
        let cmd = parse_slash_command("/help").unwrap();
        assert_eq!(cmd.name, "help");
        assert!(cmd.args.is_empty());
    }

    #[test]
    fn test_parse_command_with_args() {
        let cmd = parse_slash_command("/model sonnet").unwrap();
        assert_eq!(cmd.name, "model");
        assert_eq!(cmd.args, vec!["sonnet"]);
    }

    #[test]
    fn test_parse_command_multiple_args() {
        let cmd = parse_slash_command("/extensions load /path/to/plugin").unwrap();
        assert_eq!(cmd.name, "extensions");
        assert_eq!(cmd.args, vec!["load", "/path/to/plugin"]);
    }

    #[test]
    fn test_parse_not_slash() {
        assert!(parse_slash_command("hello").is_none());
        assert!(parse_slash_command("").is_none());
    }

    #[test]
    fn test_parse_slash_only() {
        assert!(parse_slash_command("/").is_none());
    }

    #[test]
    fn test_parse_slash_space() {
        assert!(parse_slash_command("/ ").is_none());
    }

    #[test]
    fn test_execute_help() {
        let cmd = SlashCommand {
            name: "help".to_string(),
            args: vec![],
        };
        let output = execute_slash_command(&cmd);
        assert!(output.contains("可用命令"));
        assert!(output.contains("/model"));
    }

    #[test]
    fn test_execute_model_no_args() {
        let cmd = SlashCommand {
            name: "model".to_string(),
            args: vec![],
        };
        let output = execute_slash_command(&cmd);
        assert!(output.contains("sonnet"));
    }

    #[test]
    fn test_execute_model_with_arg() {
        let cmd = SlashCommand {
            name: "model".to_string(),
            args: vec!["opus".to_string()],
        };
        let output = execute_slash_command(&cmd);
        assert!(output.contains("opus"));
    }

    #[test]
    fn test_execute_unknown_command() {
        let cmd = SlashCommand {
            name: "unknowncmd".to_string(),
            args: vec![],
        };
        let output = execute_slash_command(&cmd);
        assert!(output.contains("未知命令"));
    }

    #[test]
    fn test_known_commands_complete() {
        let cmds = known_commands();
        assert!(cmds.contains_key("help"));
        assert!(cmds.contains_key("model"));
        assert!(cmds.contains_key("continue"));
        assert!(cmds.contains_key("sessions"));
    }
}