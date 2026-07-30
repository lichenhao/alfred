# G-10: 缺少 Skill 执行引擎 — 仅有文件加载

> 优先级：P2（功能不完整）
> 创建日期：2026-07-29
> 关联：G-05（MCP 无实现）；参考 metacodes Skill 工具

## 问题

Skill 系统当前仅能从文件系统加载 SKILL.md 文件内容返回给 LLM，**没有 skill 执行引擎**——无法执行 skill 中定义的脚本、工作流或指令链。Skill 作为"知识注入"而非"能力扩展"。

## 证据

`alfred-extensions` 中的 skill 加载仅读取文件内容：

```rust
// 仅读取 SKILL.md 文件内容，返回给 LLM 作为上下文
// 无脚本执行
// 无工作流引擎
// 无 skill 间依赖管理
```

`alfred-tools/src/meta.rs` 中无 `SkillTool`——metacodes 有 `Skill` 工具可直接调用 skill。

## 与参考产品对照

### metacodes

`src/tools.zig:76-87` — `Skill` 是一等工具：
```zig
| Skill | ❌ | 调用 skill |
```
- Skill 可通过 `Skill` 工具直接调用
- Skill 有 `describe_fn` 动态 description override
- Skill 的 `InputSchema` 运行时构造
- Skill 可引用 `scripts/` 和 `assets/` 目录

### claude-code

- 有完整的 skill 加载和执行机制
- Skill 可引用 `scripts/foo.py`，优先运行脚本而非重写代码
- Skill 有 `references/` 目录，按需加载
- Skill 有 `assets/` 和 templates 复用

### pi

- 工具系统有 `addedToolNames` 机制，skill 可动态注册为新工具
- `splitDeferredTools` 按需加载 skill 工具

## 影响

- **Skill 仅是文本注入**：加载 SKILL.md 后 LLM 需要自行解释和执行，而非系统级执行
- **无法运行 skill 脚本**：SKILL.md 中引用的 `scripts/foo.py` 无法被自动执行
- **无 skill 组合**：无法将多个 skill 组合为工作流
- **与 metacodes/claude-code 的 skill 执行能力差距明显**

## 修复方案

1. 新增 `SkillTool` — 通过工具接口调用 skill：
   - 输入：skill name + arguments
   - 执行：加载 SKILL.md → 解析指令 → 执行脚本/工作流 → 返回结果
2. Skill 执行引擎：
   - 解析 SKILL.md 中的 `scripts/` 引用，通过 `caps.shell.execute()` 运行
   - 支持 skill 间依赖（一个 skill 可调用另一个 skill）
   - 支持 `references/` 目录按需加载
3. Skill 注册表：
   - 从 `.claude/skills/` 和 `<repo>/.claude/skills/` 加载
   - 运行时可通过 `addedToolNames` 机制动态注册

## 验收

- `Skill("commit")` 能加载 commit skill 并执行其工作流
- SKILL.md 中引用的 `scripts/foo.py` 被自动执行
- Skill 可引用 `references/` 中的文件
- 黑盒测试：agent 能通过 skill 完成复杂工作流