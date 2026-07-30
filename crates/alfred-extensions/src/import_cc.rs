//! import-cc — claude-code 插件转换
//!
//! 将 claude-code 的 commands (.md) 和 skills (SKILL.md) 转换为 alfred 插件格式。

use std::path::{Path, PathBuf};
use std::fs;
use tracing::info;

/// 将 claude-code 目录转换为 alfred 插件目录
pub fn import_claude_code(src: &Path, dest: &Path, plugin_name: &str) -> Result<PathBuf, ImportError> {
    if !src.is_dir() {
        return Err(ImportError::SourceNotFound(src.to_path_buf()));
    }

    // 创建目标插件目录
    let plugin_dir = dest.join(plugin_name);
    fs::create_dir_all(&plugin_dir)
        .map_err(|e| ImportError::IoError(e.to_string()))?;

    // 生成 plugin.toml
    let manifest = format!(
        r#"[plugin]
name = "{}"
version = "0.1.0"
description = "Imported from claude-code"

[permissions]
read = ["./**"]
"#,
        plugin_name
    );
    fs::write(plugin_dir.join("plugin.toml"), manifest)
        .map_err(|e| ImportError::IoError(e.to_string()))?;

    // 转换 commands (.md → commands/)
    let cc_commands = src.join(".claude").join("commands");
    if cc_commands.is_dir() {
        let dest_commands = plugin_dir.join("commands");
        fs::create_dir_all(&dest_commands)
            .map_err(|e| ImportError::IoError(e.to_string()))?;
        copy_md_files(&cc_commands, &dest_commands)?;
        info!("imported commands from {}", cc_commands.display());
    }

    // 转换 skills (SKILL.md → skills/<name>/)
    let cc_skills = src.join(".claude").join("skills");
    if cc_skills.is_dir() {
        let dest_skills = plugin_dir.join("skills");
        fs::create_dir_all(&dest_skills)
            .map_err(|e| ImportError::IoError(e.to_string()))?;
        copy_skill_dirs(&cc_skills, &dest_skills)?;
        info!("imported skills from {}", cc_skills.display());
    }

    // 直接 commands/ 和 skills/ 目录（无 .claude 前缀）
    let cc_commands_alt = src.join("commands");
    if cc_commands_alt.is_dir() {
        let dest_commands = plugin_dir.join("commands");
        fs::create_dir_all(&dest_commands)
            .map_err(|e| ImportError::IoError(e.to_string()))?;
        copy_md_files(&cc_commands_alt, &dest_commands)?;
    }

    let cc_skills_alt = src.join("skills");
    if cc_skills_alt.is_dir() {
        let dest_skills = plugin_dir.join("skills");
        fs::create_dir_all(&dest_skills)
            .map_err(|e| ImportError::IoError(e.to_string()))?;
        copy_skill_dirs(&cc_skills_alt, &dest_skills)?;
    }

    Ok(plugin_dir)
}

/// 复制 .md 文件
fn copy_md_files(src: &Path, dest: &Path) -> Result<usize, ImportError> {
    let mut count = 0;
    if let Ok(entries) = fs::read_dir(src) {
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.extension().map(|e| e == "md").unwrap_or(false) {
                let file_name = match path.file_name() {
                    Some(n) => n,
                    None => continue,
                };
                let dest_path = dest.join(file_name);
                fs::copy(&path, &dest_path)
                    .map_err(|e| ImportError::IoError(e.to_string()))?;
                count += 1;
            }
        }
    }
    Ok(count)
}

/// 复制 skill 目录（每个子目录含 SKILL.md）
fn copy_skill_dirs(src: &Path, dest: &Path) -> Result<usize, ImportError> {
    let mut count = 0;
    if let Ok(entries) = fs::read_dir(src) {
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.is_dir() {
                let skill_file = path.join("SKILL.md");
                if skill_file.exists() {
                    let skill_name = match path.file_name() {
                        Some(n) => n.to_string_lossy().to_string(),
                        None => continue,
                    };
                    let dest_skill_dir = dest.join(&skill_name);
                    fs::create_dir_all(&dest_skill_dir)
                        .map_err(|e| ImportError::IoError(e.to_string()))?;
                    let dest_skill_file = dest_skill_dir.join("SKILL.md");
                    fs::copy(&skill_file, &dest_skill_file)
                        .map_err(|e| ImportError::IoError(e.to_string()))?;
                    count += 1;
                }
            } else if path.file_name().map(|n| n == "SKILL.md").unwrap_or(false) {
                // 顶层 SKILL.md
                fs::copy(&path, dest.join("SKILL.md"))
                    .map_err(|e| ImportError::IoError(e.to_string()))?;
                count += 1;
            }
        }
    }
    Ok(count)
}

/// 导入错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum ImportError {
    #[error("source not found: {0}")]
    SourceNotFound(PathBuf),
    #[error("io error: {0}")]
    IoError(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_import_cc_commands() {
        let src = TempDir::new().unwrap();
        let dest = TempDir::new().unwrap();

        // 创建模拟 claude-code 目录
        let cc_commands = src.path().join(".claude").join("commands");
        fs::create_dir_all(&cc_commands).unwrap();
        fs::write(cc_commands.join("test-cmd.md"), "# Test Command\nThis is a test.").unwrap();

        let plugin_dir = import_claude_code(src.path(), dest.path(), "cc-plugin").unwrap();
        assert!(plugin_dir.join("plugin.toml").exists());
        assert!(plugin_dir.join("commands").join("test-cmd.md").exists());

        // 验证 manifest
        let manifest_content = fs::read_to_string(plugin_dir.join("plugin.toml")).unwrap();
        assert!(manifest_content.contains("cc-plugin"));
    }

    #[test]
    fn test_import_cc_skills() {
        let src = TempDir::new().unwrap();
        let dest = TempDir::new().unwrap();

        let cc_skills = src.path().join(".claude").join("skills");
        let skill_dir = cc_skills.join("my-skill");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(skill_dir.join("SKILL.md"), "# My Skill\nA test skill.").unwrap();

        let plugin_dir = import_claude_code(src.path(), dest.path(), "cc-skills").unwrap();
        assert!(plugin_dir.join("skills").join("my-skill").join("SKILL.md").exists());
    }

    #[test]
    fn test_import_cc_no_source() {
        let result = import_claude_code(Path::new("/nonexistent"), Path::new("/tmp"), "test");
        assert!(result.is_err());
    }

    #[test]
    fn test_import_cc_empty_source() {
        let src = TempDir::new().unwrap();
        let dest = TempDir::new().unwrap();

        // 空源目录——仍然生成 manifest
        let plugin_dir = import_claude_code(src.path(), dest.path(), "empty-plugin").unwrap();
        assert!(plugin_dir.join("plugin.toml").exists());
    }

    #[test]
    fn test_import_cc_alt_paths() {
        let src = TempDir::new().unwrap();
        let dest = TempDir::new().unwrap();

        // 直接 commands/ 和 skills/ 目录（无 .claude 前缀）
        let commands_dir = src.path().join("commands");
        fs::create_dir_all(&commands_dir).unwrap();
        fs::write(commands_dir.join("alt-cmd.md"), "# Alt Command").unwrap();

        let skills_dir = src.path().join("skills").join("alt-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(skills_dir.join("SKILL.md"), "# Alt Skill").unwrap();

        let plugin_dir = import_claude_code(src.path(), dest.path(), "alt-plugin").unwrap();
        assert!(plugin_dir.join("commands").join("alt-cmd.md").exists());
        assert!(plugin_dir.join("skills").join("alt-skill").join("SKILL.md").exists());
    }
}