# 四款 Agent 产品设计对比报告

> **对比对象**：metacodes · forgecode · pi · claude-code
> **生成日期**：2026-07-30
> **颗粒度**：模块 / 类型 / 工具 / 事件 级别
> **方法**：源码静态分析（explorer agent 深度遍历四个本地仓库）
> **数据来源**：`D:\works\github\cc-t2z\metacodes`（Zig）、`D:\works\github\forgecode`（Rust）、`D:\works\github\pi`（TypeScript）、`D:\works\github\claude-code-main`（TypeScript/Bun）

---

## 0. 速览矩阵

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 语言/运行时 | Zig 0.16-dev，静态二进制 ~588K | Rust（Edition 2024），25 crates | TypeScript（Node/Bun），6 packages | TypeScript（Bun），~1900 文件 |
| 产品定位 | Claude Code 精密复刻 + 内核 C ABI | 可扩展 Coding Agent + 服务端 | 自扩展 Coding Agent Harness（插件为核心） | 商业旗舰 CLI |
| 启动延迟 | <10ms | 中 | 中 | 中 |
| 扩展范式 | MCP + Skills + Agents + 5-hooks + 内核 C ABI | MCP + Skills + Custom Commands + Agents + Hooks + 自定义 Provider | **扩展即一切**（TS 模块 + ExtensionAPI） | MCP + Skills + Subagents + 30+ Hooks + Plugins + Marketplaces |
| 主力模型供应商数 | 3（Anthropic/OpenAI/Gemini，Provider vtable） | **40+**（声明式 provider.json，最丰富） | **37**（pi-ai 统一抽象） | 仅 Anthropic 系（含 Bedrock/Vertex/Foundry） |
| 内置工具数 | **~41**（最丰富，含 Cron/Team/KG/CodeMap） | 16（+ MCP/Agent 动态） | **7**（最精简，其余交给扩展） | ~30（含大量 feature-gated 内部工具） |
| 权限/安全模型 | 6 模式 + 决策链 + macOS Seatbelt 沙箱 | restricted 模式 + Policy 树 + worktree 沙箱 | **无内置**（项目信任 + 扩展钩子，明确声明） | 5 模式 + 规则 + 沙箱 + AI 分类器（最完备） |
| 子代理/并行 | Task/TaskBatch/Swarm teammate + worktree 隔离 | Task 工具 + 并行 `join_all` + 3 内置 agent | **无内置**（扩展模式） | Agent 工具 + Team/Swarm + Coordinator 模式 |
| 记忆系统 | CLAUDE.md + AutoMem memdir + **tinykg 知识图谱** | 远程语义搜索服务 + 会话 SQLite | 会话树 JSONL/SQLite（无跨会话记忆） | transcripts + memdir + auto-dream 持久记忆 |
| MCP | stdio 客户端 + elicitation | stdio + HTTP + OAuth + 信任哈希 | **明确不支持**（建议 Skills/扩展替代） | stdio/sse/http/ws/sdk + 企业白名单 + OAuth/XAA |
| Hooks 事件数 | 5（PreToolUse/PostToolUse/Stop/PreCompact/PostCompact） | 6（Start/End/Request/Response/ToolcallStart/End） | **30+**（扩展事件总线即 Hooks） | **27+**（含 PermissionRequest/TeammateIdle/FileChanged 等） |
| 独有能力 | tinykg KG、CodeMap/FindSymbol LSP、Daemon/Web、Cron 调度、C ABI SDK | 服务端语义搜索、HTML 会话导出、数据生成（`forge data`）、Forge CI/CD | 自扩展 TS Harness、Unix-socket IPC supervisor、会话分支树 | Coordinator/Swarm、auto-dream 记忆、Cron/远程触发、IDE bridge、Plugin Marketplace、1M 上下文 |

---

## 1. 插件 / 扩展系统（共性 + 差异）

这是四者差异最大、最能定义产品身份的维度。

### 1.1 扩展机制对比表

| 能力点 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| **MCP 客户端** | ✅ stdio + elicitation | ✅ stdio + HTTP(SSE) + OAuth | ❌ 明确不做 | ✅ stdio/sse/http/ws/sdk，最全 |
| MCP 工具命名空间 | `<server>__<tool>` | `mcp_{server}_tool_{tool}` | — | `mcp__server__tool`（可去前缀） |
| MCP 信任/安全 | config.json 声明 | **FNV-64 哈希信任库**（持久 accept/reject） | — | 企业 allow/deny 白名单（serverName/command/url） |
| MCP OAuth | ❌ | ✅（client_id/scopes/动态注册/RFC8414） | — | ✅ + XAA 跨应用访问 |
| **自定义斜杠命令** | ❌（仅 Skill 充当 `/skill`） | ✅ Markdown + YAML frontmatter（`.forge/commands/`） | ✅ `.pi/prompts/*.md` | ✅ prompt/local/local-jsx 三类 + Skills |
| **Skills** | ✅ CC 兼容（frontmatter + `$ARGUMENTS`/`@path`/`` !cmd `` + inline/fork） | ✅（`SKILL.md` + scripts/references） | ✅ **agentskills.io 规范**（XML 注入 system prompt） | ✅（frontmatter + paths glob 激活 + fork） |
| **Subagents 定义** | ✅ `.metacodes/agents/*.md` + `--agents` JSON（11 frontmatter 字段） | ✅ `.forge/agents/*.md`（id/title/tools/reasoning/system_prompt） | ❌（仅扩展示例） | ✅ `.claude/agents/*.md` + JSON（tools/disallowedTools/mcpServers/hooks/permissionMode） |
| **运行时扩展 API** | C ABI（AgentCore vtable） | Rust trait + tool macros | **ExtensionAPI（最强）**：registerTool/Command/Shortcut/Flag/Provider/Renderer + 30+ 事件 | Hooks + MCP + Plugins |
| **Hooks 数量** | 5 | 6 | 30+（扩展事件） | **27+**（含 PermissionRequest/TeammateIdle/FileChanged/Elicitation） |
| **Plugin 包/Marketplace** | 插件目录（agents/skills 注入） | 全局/项目 skills/commands/agents | package.json `"pi"` 字段（extensions/themes/skills/prompts） | **Plugin Marketplace**（claude plugin install + marketplace add） |
| **热重载** | ❌ | ❌ | ✅ jiti/virtualModules 运行时加载 | ❌（需重启） |
| **Settings 分层** | 5 层（Managed>CLI>Local>Project>User） | 3 源（legacy>defaults>global>env） | 项目信任 + settings.json | **6 源**（policy>flag>user>project>local>cliArg/command/session） |

### 1.2 设计哲学差异

- **metacodes**：以"内核稳定性 + 标准 MCP/Skills"为扩展面，C ABI 是给嵌入式集成（SDK）的入口。扩展点相对收敛，但 Hooks 明确标注了 25 个 cc 事件"未实现"，诚实但偏少。
- **forgecode**：扩展面最"工业风"——Provider 声明式 JSON（40+）、Custom Provider 内联、CI/CD 工作流生成、服务端语义搜索。扩展偏"配置驱动"而非"代码驱动"。
- **pi**：**扩展是产品本身**。核心只有 7 工具，plan mode/todos/MCP/子代理全部由扩展实现。ExtensionAPI 是最强的运行时扩展接口（可注册工具、命令、快捷键、CLI flag、Provider、消息渲染器），且事件总线覆盖 30+ 钩子点。明确放弃 MCP（"用 Skills/扩展替代"）。
- **claude-code**：扩展面最广最深——MCP 全协议栈、27+ Hooks、Subagents + Swarm + Coordinator、Plugin Marketplace、输出样式、IDE bridge、Skills 路径 glob 激活。商业产品的"全都要"。

---

## 2. 工具系统（共性 + 差异）

### 2.1 内置工具全量对比

| 工具类别 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| **文件读** | Read（图片/PDF/LSP outline） | FSRead（行范围/图片/PDF） | read（offset/limit/图片缩放） | Read（文本/图片/PDF/notebook/范围） |
| **文件写** | Write | FSWrite | write | Write |
| **文件编辑** | Edit + **ApplyPatch**（codex 风格事务） | patch（5 操作）+ multi_patch + fuzzy/gRPC 回退 | edit（multi-edit，diff/patch 输出） | Edit（multi-edit） |
| **文件删除** | —（用 Bash） | FSRemove | — | — |
| **撤销/快照** | — | **FSUndo**（文件级快照恢复） | — | —（/rewind 会话级） |
| **Glob 搜索** | Glob（ripglob） | FSSearch（files_with_matches） | find | Glob（ripgrep） |
| **Grep 内容搜索** | Grep（ripgrep，offset/head_limit 分页） | FSSearch（content/count/multiline） | grep | Grep（ripgrep） |
| **语义搜索** | — | **sem_search**（远程向量服务） | — | — |
| **代码符号** | **CodeMap + FindSymbol**（LSP documentSymbol） | — | — | LSP（feature-gated） |
| **Shell 执行** | Bash（setpgid/SIGTERM→SIGKILL） | Shell（cwd/env/keep_ansi） | bash（OutputAccumulator/全量写临时文件） | Bash（run_in_background/沙箱感知）+ PowerShell |
| **后台 Shell** | BashOutput + KillShell + **Monitor**（ring-buffer） | — | — | BashOutput + KillShell（兼容）+ TaskOutput/TaskStop |
| **Notebook** | NotebookEdit | — | — | NotebookEdit |
| **Web 抓取** | WebFetch（curl --max-time 15） | NetFetch（HTTP→markdown） | — | WebFetch（提取+分析） |
| **Web 搜索** | WebSearch（包 Anthropic server-tool） | — | — | WebSearch |
| **网络域名过滤** | WebSearch allowed/blocked_domains | — | — | WebSearch allowed/blocked_domains |
| **任务/Todo** | TaskCreate/Get/List/Update/Stop（KG 投影字段） | todo_write/todo_read | —（扩展） | TodoWrite（legacy）+ TaskCreate/Get/Update/List/Stop/Output（v2） |
| **子代理** | Task + **TaskBatch**（并行 ≤8/≤32）+ Agent 别名 | task（agent_id + 并行 join_all） | —（扩展） | Agent（Task legacy）+ TeamCreate/Delete + SendMessage |
| **Plan 模式** | EnterPlanMode/ExitPlanMode（XML 提取 + 审批） | plan（写 plans/）+ muse agent | —（扩展 --plan） | EnterPlanMode/ExitPlanMode(V2) + ultraplan |
| **Worktree** | EnterWorktree/ExitWorktree（`.metacodes/worktrees/`） | —（CLI `--sandbox` 创建 worktree） | —（扩展模式） | EnterWorktree/ExitWorktree + --tmux + --agent-teams |
| **MCP 资源** | ListMcpResources/ReadMcpResource | —（通过 mcp_* 工具） | — | ListMcpResources/ReadMcpResource |
| **Skill 调用** | Skill（inline/fork） | skill（fetch 内容） | —（/skill-name） | Skill |
| **用户提问** | AskUserQuestion（1-9 问题，2-4 选项，multiSelect） | Followup | — | AskUserQuestion |
| **记忆** | **KgRemember + KgRecall**（BM25） | — | — | —（memdir 工具内部） |
| **定时** | **CronCreate/Delete/List**（会话作用域） | — | — | CronCreate/Delete/List + RemoteTrigger |
| **通知** | PushNotification | — | — | PushNotification + SubscribePR/SuggestBackgroundPR |
| **工具发现** | ToolSearch（延迟工具激活） | — | — | ToolSearch |
| **结构化输出** | — | — | — | StructuredOutput |
| **Sleep/主动** | — | — | — | Sleep（PROACTIVE/KAIROS） |
| **团队协作** | TeamCreate/Delete + SendMessage（Swarm） | — | — | TeamCreate/Delete + SendMessage + Coordinator |
| **配置** | — | — | — | Config（ant-only） |
| **数据生成** | — | **forge data**（JSONL + schema 工具） | — | — |
| **会话 HTML 导出** | —（web 前端） | **conversation_html**（auto_dump） | /export HTML/JSONL | — |

### 2.2 工具定义与执行

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 定义方式 | comptime `[]const ToolEntry` + 函数指针 | `ToolCatalog` enum + `#[tool_description]` 宏 + JsonSchema | TypeBox `TSchema` + `AgentTool`/`ToolDefinition` 接口 | Zod `inputSchema` + `Tool` 接口（`buildTool`） |
| Schema 生成 | comptime json.InputSchema | 编译期 `#[tool_description_file]` + JsonSchema 派生 | TypeBox 运行时 schema | Zod → JSON Schema（MCP） |
| 描述动态化 | `describe_fn`（PromptContext）+ `TOOL_DESC_*` env A/B | Handlebars 渲染 description | `promptSnippet` 静态 | `prompt()`/`description()` 方法 |
| 并发安全判定 | `isConcurrencySafe` 白名单 + Bash 命令解析（readonly 段） | —（顺序执行系统工具） | per-tool `executionMode`（sequential/parallel） | `isConcurrencySafe` flag |
| 最大并发 | 8（`MAX_TOOL_CONCURRENCY`） | Task 并行 join_all | 默认 parallel（preflight 顺序） | 并发安全工具并行 |
| 工具超时 | per-tool timeout | `tool_timeout_secs`（agent 豁免） | per-tool timeout | Bash timeout |
| 失败熔断 | `MAX_SAME_TOOL_ERROR=3` + `MAX_ZERO_GAIN_REPEAT=3` | `max_tool_failure_per_turn` + doom-loop 检测 | — | denial tracking |
| 工具名修复 | `resolveToolNameExact`（无损规范化）+ Levenshtein 建议 | — | — | — |

---

## 3. Agent 主循环

### 3.1 循环架构

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 形态 | 同步 while 循环（单线程 + thread pool） | Orchestrator + tokio async | 两层：无状态 `runAgentLoop` + 有状态 `Agent`/`AgentHarness` | async generator `query()` |
| 入口 | `agent_loop.zig:465 run()` | `orch.rs run()` | `agent-loop.ts:94` + `harness/agent-harness.ts` | `query.ts:307 query()` |
| 最大轮次 | 400（兜底） | `max_requests_per_turn` | — | `maxTurns` + taskBudget |
| 流式 | SSE 解析 + text_chunk 事件 | `into_full_streaming` + MpscStream | `StreamFn`（sse/websocket/websocket-cached/auto） | streaming + StreamEvent |
| 预取优化 | **stream_prefetch**（流式中预取并发安全工具） | — | — | parallel prefetch at boot |
| 上下文超限恢复 | `recoverContextWindowExceeded`（丢最旧重试） | Compactor（eviction_window） | overflow→compact→重试 | maxOutputTokens 恢复 + reactive compact |
| 熔断器 | same-tool-error + zero-gain（3） | doom-loop 检测 + max_tool_failure | — | —（taskBudget） |
| 暂停/恢复 | **L3 suspend**（UiPending→SuspendInfo→resumeRun） | — | steer/followUp 队列 | session backgrounding |
| 中断注入 | abort + 背景请求 | Followup 工具让出 | **steer/followUp/nextTurn** 三队列 + QueueMode | SendMessage + steer |
| 工具结果预算 | — | truncate_fetch/search/shell | transformContext 剪枝 | **applyToolResultBudget**（超限落盘 + 预览） |

### 3.2 系统提示组装

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 静态段 | INTRO/SYSTEM/DOING_TASKS/ACTIONS/USING_TOOLS/TONE/OUTPUT_EFFICIENCY（cc prompts.ts 移植） | agent.system_prompt（Handlebars） | buildSystemPrompt（persona+tools+guidelines+docs+context+skills） | getSystemContext（cc 移植） |
| 动态段 | Environment/Memory/Skills/Subagents/KG/Deferred | env（cwd/git/platform） | project_context（AGENTS.md/CLAUDE.md） | git status + CLAUDE.md + memory |
| CLAUDE.md 加载 | 层级（User>Project>Local）+ `@import` 递归 + `<system-reminder>` 包裹 | AGENTS.md（global+project） | `loadProjectContextFiles`（cwd 向上） | 层级（Managed>User>Project>Local）+ `@path` + rules/*.md |
| 提示缓存 | 3 provider 归一化 + cache-break 检测 | merge_system_messages | — | 排序工具稳定 + cache_control 断点 |

---

## 4. 上下文 / 文件管理

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 压缩策略 | **真实模型摘要**（compact_summary）+ 任务锚点附录 + 微压缩 + 兜底丢最旧 | Compactor（retention/eviction window + token/turn/message 阈值） | **自动压缩**（reserveTokens/keepRecentTokens）+ 分支摘要 | auto/reactive/micro/sessionMemory 多级 + PreCompact/PostCompact hooks |
| 压缩触发 | pre-sampling + model-switch + post-tool | on_turn_end + token_threshold | overflow→compact→重试 | threshold + reactive |
| gitignore | ✅（ripgrep --no-ignore 语义） | ✅（`ignore` crate，.gitignore/.ignore/.forgeignore） | ✅（`ignore` npm，.gitignore/.ignore/.fdignore） | ✅（respectGitignore + .ignore） |
| 文件读取限制 | 图片 ≤3.75MB，/dev/* 黑名单 | max_read_lines/max_file_size/max_image | DEFAULT_MAX_LINES/BYTES | maxResultSizeChars |
| 必读先验 | ReadState（Write/Edit 前强制 stat） | — | — | — |
| 工具结果落盘 | — | — | — | **toolResultStorage**（超限落盘 + 预览） |

---

## 5. 模型 / Provider 支持

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| Provider 抽象 | Provider vtable（modelFn/sendStreamFn/...） | `ProviderResponse` enum（OpenAI/Anthropic/Bedrock/Google/OpenCode） | KnownApi（11 种 API）+ 37 providers | firstParty/bedrock/vertex/foundry |
| 内置 Provider 数 | 3（Anthropic/OpenAI/Gemini） | **40+**（声明式 provider.json，含 OpenRouter/Cerebras/xAI/Bedrock 等） | **37**（含 Radius 自有网关、Copilot、各 CN 镜像） | 仅 Anthropic 系（3 部署形态） |
| 自定义 Provider | base_url 覆盖 | ✅ 内联 `[[providers]]` + 动态模型 URL | ✅ `registerProvider`（OAuth/streamSimple/refreshModels） | — |
| Bedrock/Vertex | ❌（无 SigV4） | ✅（vertex_ai/bedrock + Google ADC） | ✅（bedrock-converse-stream/google-vertex） | ✅（region 前缀 + ARN profile） |
| OAuth 设备流 | — | ✅（GitHub Copilot） | ✅（/login + 多 provider OAuth） | ✅ + XAA |
| 模型目录 | 启动时 `GET /v1/models` 探测 | provider.json（URL 或硬编码列表） | models.generated.ts（per-provider JSON） | configs.ts（硬编码 + alias） |
| 模型别名 | — | — | — | sonnet/opus/haiku/best + `[1m]` |
| 模型回退 | ❌（单模型） | — | — | `--fallback-model`（print 模式） |
| 推理力度 | none/minimal/low/medium/high/xhigh/max | ReasoningConfig（effort + max_tokens + exclude） | thinkingLevelMap（per-model） | effortLevel（low/medium/high[/max]） |
| 1M 上下文 | — | — | — | ✅（has1mContext + 白名单） |
| 知识截止表 | ✅（claude-*-4-* 映射，写入 system prompt） | — | — | — |

---

## 6. 子代理 / 并行 / Swarm

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 子代理工具 | Task + **TaskBatch**（fan-out ≤8/≤32）+ Agent 别名 | task（agent_id + tasks[]） | ❌（仅扩展示例 subagent/） | Agent（Task legacy） |
| 内置 Agent | Explore/Plan/general-purpose | **forge**（实现）/muse（规划）/sage（研究，只读） | — | general-purpose/statusline-setup + gated explore/plan/verification/coordinator |
| 后台子代理 | ✅ run_in_background + AgentJobRegistry（MAX_BG_JOBS=8）+ TaskOutput/TaskStop | —（Task 同步） | — | ✅ run_in_background + TaskOutput/TaskStop（落盘） |
| 并行批处理 | **TaskBatch**（≤8 并发） | join_all（多 task 工具调用 + 单调用内多 task） | —（parallel 工具执行） | FORK_SUBAGENT（共享 prompt cache） |
| 隔离方式 | worktree（`.metacodes/worktrees/`）+ 独立 arena | Context::default().initiator("agent") | — | worktree（symlinkDirectories/sparsePaths） |
| Swarm/团队 | ✅ **in-process teammate**（thread，MAX_TEAMMATES=8）+ **out-of-process teammate**（fork+exec + worktree）+ mailbox + tinykg DAG | — | — | ✅ TeamCreate/Delete + SendMessage + **Coordinator 模式**（COORDINATOR_MODE）+ team memory sync |
| 消息总线 | file mailbox + SendMessage（广播 `*`） | — | — | SendMessage + SharedBattlefield |
| 权限桥接 | teammate fail-closed（no_interactive_prompt） | — | — | leader-permission-bridge |

---

## 7. 权限 / 安全

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 权限模式数 | **6**（default/accept_edits/plan/auto/dont_ask/bypass） | restricted 开关 | **0**（无内置） | 5（default/acceptEdits/bypassPermissions/dontAsk/plan）+ auto/bubble（内部） |
| 规则语法 | allow/ask/deny + matcher | Policy 树（Simple/All/Any/Not + Permission + Rule） | — | Bash(git *)/Read(*.ts)/WebFetch(domain:)/Edit(/path) |
| 决策链 | PreToolUse>skill>settings(deny>allow>ask)>protected>memdir>legacy>readonly-bash>sandbox>mode | restricted 模式才启用 | beforeToolCall/afterToolCall 钩子（block） | deny>ask>checkPermissions>requiresUserInteraction>safety>mode |
| 受保护路径 | ✅（.git/.env/.ssh/.aws 等，强制 ask） | — | — | ✅（.git/.claude/.vscode/shell configs，bypass 免疫） |
| 沙箱实现 | **macOS Seatbelt SBPL**（profile.zig） | CLI `--sandbox`（git worktree） | 无（容器化文档指引 Docker/Gondolin） | **SandboxManager**（网络+文件系统+域名，Bash 自动放行） |
| 路径逃逸防护 | **B1 修复**（4 处 unescape + grep 守卫单接缝） | — | — | realpath normalize |
| 危险命令检测 | readonly bash 解析（stripWrappers） | —（依赖 policy 配置） | — | autoAllowBashIfSandboxed + classifier |
| 自动审批/分类器 | auto 模式 + readonly bash | — | — | **yoloClassifier/bashClassifier**（2 阶段 XML）+ async 分类器 |
| 持久化规则 | SessionRules（always-allow/session-deny） | PolicyPermission（Accept and Remember） | — | addRules/replaceRules 到 user/project/local/session |
| 脚本化答案 | `--answers-file`/`METACODES_ANSWERS` | — | — | —（print 模式跳过 trust） |
| 工具危险元数据 | — | — | — | `isDestructive`/`isOpenWorld`/`classifierApprovable` |

---

## 8. UI / TUI

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 框架 | 自研 raw-mode TUI（repl/tui/） | rustyline + 自研 markdown_stream + nucleo 模糊选择 | **自研差分渲染 TUI**（非 Ink） | **React + Ink** |
| Markdown 渲染 | render.zig + 语法高亮（highlight/） | forge_markdown_stream（streamdown + syntect） + termimad | Markdown 组件 | HighlightedCode 等 |
| Diff 视图 | LCS diff + edit_hl_cache | forge_display/diff.rs | diff.ts 组件 | FileEditToolDiff.tsx |
| Vim 模式 | ✅（vim.zig） | ✅（rustyline vim） | — | ✅（vim/） |
| 语音输入 | — | — | — | ✅（voice/ + useVoice） |
| 图片显示 | — | —（vision 模型读取） | ✅ Kitty/iTerm2 图形协议 | ClickableImageRef + 缩放 |
| 主题 | auto/dark/light/mono | 主题支持 | 可加载主题（.pi/themes/） | /theme /color |
| 状态栏 | statusline.zig + status_bar widget | ZSH rprompt（成本显示） | footer/status-indicator | statusline setting |
| 斜杠命令 | 硬编码（~25）+ `/<skill>` 回退 | /command-name | 内置 ~20 + 扩展注册 | typeahead palette + unifiedSuggestions |
| Plan 审批 UI | exit_plan_mode 对话框 | — | — | ExitPlanModeV2 + /plan |
| AskUser 向导 | side-by-side 预览 | forge_select（multi-select/preview） | — | PermissionRequest 组件 |
| 后端抽象 | UiBackend vtable（Tui/Writer/Headless/Tee） | — | ExtensionMode（tui/rpc/json/print） | screens（REPL/Doctor/Resume） |
| Agent 树视图 | agent_tree widget | — | tree-selector | — |
| Pager | pager widget | — | — | — |
| 吉祥物/贴纸 | — | — | — | buddy sprite + stickers（feature） |

---

## 9. 会话 / 记忆 / 状态

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 会话存储 | `~/.metacodes/projects/<cwd_hash>/<id>/transcript.jsonl + meta.json + suspend.json` | **SQLite（Diesel）** conversations 表 | **JSONL**（默认）+ **SQLite**（node:sqlite 可选） | `~/.claude/projects/<cwd>/` transcripts |
| 会话结构 | 线性 JSONL + compact_summary 投影 | 父子树（子代理会话） | **分支树**（fork/clone/navigateTree + branch_summary） | 线性 + fork/resume |
| 恢复 | /resume + --session + --suspendable/--resume-response | 会话列表 | /resume + /fork + /clone + /tree | --resume/--continue/--from-pr/--fork-session |
| 多会话 | Daemon SessionRegistry | — | **server IPC supervisor**（多实例） | claude server（--port/--unix） |
| 跨会话记忆 | **CLAUDE.md + AutoMem memdir + tinykg KG**（BM25） | 远程语义搜索服务（workspace sync） | ❌（无跨会话学习） | **memdir + auto-dream**（后台整合）+ extractMemories + MagicDocs |
| 记忆工具 | KgRemember/KgRecall | — | — | /memory 命令 |
| 记忆层级 | — | — | — | MemoryLevel（Session/Project/ProjectGroup/User） |
| 检查点/回滚 | —（transcript 重放） | **FSUndo**（文件快照） | 分支摘要 | **/rewind + /teleport** + fileHistory |
| 成本追踪 | pricing.zig + cost_budget_usd | SessionMetrics（token/cost）+ 货币转换 | SessionStats（costTotal） | attribution + denialTracking |
| 事件溯源 | diag_* 事件 | — | EventBus | OpenTelemetry + gRPC |
| HTML 导出 | web 前端 | **conversation_html**（auto_dump） | /export HTML/JSONL | — |
| 录制/重放 | **--record cassette**（确定性重放） | — | — | — |

---

## 10. Hooks 与自动化

| 维度 | metacodes | forgecode | pi | claude-code |
|---|---|---|---|---|
| 事件数 | **5** | 6 | **30+** | **27+** |
| 事件类型 | PreToolUse/PostToolUse/Stop/PreCompact/PostCompact | Start/End/Request/Response/ToolcallStart/End | project_trust/resources_discover/session_*/context/before_provider_*/after_provider_response/before_agent_start/agent_*/turn_*/message_*/tool_execution_*/model_select/thinking_level_select/user_bash/input/tool_call/tool_result | PreToolUse/PostToolUse/PostToolUseFailure/Notification/UserPromptSubmit/SessionStart/SessionEnd/Stop/StopFailure/SubagentStart/SubagentStop/PreCompact/PostCompact/PermissionRequest/PermissionDenied/Setup/TeammateIdle/TaskCreated/TaskCompleted/Elicitation/ElicitationResult/ConfigChange/WorktreeCreate/WorktreeRemove/InstructionsLoaded/CwdChanged/FileChanged |
| Hook 类型 | command（shell） | 内部 EventHandle trait | 扩展事件处理器 | command/prompt/http/agent（4 类） |
| 阻塞语义 | exit 2 / `{"decision":"block"}` | — | ToolCallEventResult.block | exit 2 阻塞 / async 后台 / asyncRewake 唤醒 |
| 输入重写 | ✅ `{"updatedInput":{}}`（链式） | — | ✅ tool_call 事件原地改 input | — |
| 上下文注入 | PostToolUse additionalContext | — | — | PostToolUse additionalContext |
| 配置来源 | settings 分层合并 | 内部组装 | 扩展注册 | settings + agent/skill frontmatter + plugins + session |
| HTTP hook | — | — | — | ✅（url/headers/allowedEnvVars + SSRF 守卫） |
| LLM hook | — | — | — | ✅ prompt/agent 类型 |
| 定时自动化 | **Cron 工具**（会话作用域） | — | — | **Cron + RemoteTrigger**（PROACTIVE/KAIROS） |
| 文件监听 | — | — | — | **FileChanged watcher** |

---

## 11. 独有 / 特色能力

### 11.1 metacodes 独有
- **tinykg 知识图谱**：独立子进程图数据库，BM25 词法检索，Plan 提交 DAG，跨会话持久（`KgRemember`/`KgRecall`）。
- **CodeMap + FindSymbol**：LSP documentSymbol 代码结构化感知（claude-code 的 LSP 是 feature-gated 内部）。
- **ApplyPatch**：codex 风格事务补丁工具。
- **Monitor 工具**：ring-buffer 行流式监控长命令。
- **AgentCore C ABI**：`metacodes_agentcore_get_api` vtable，Zig/Rust SDK，嵌入式集成面。
- **Daemon/Web 双形态**：`--web` HTTP+SSE 浏览器前端 + `serve`/`serve-multi` UDS+NDJSON。
- **L3 suspend/resume**：跨进程暂停恢复（UiPending→SuspendInfo→resumeRun）。
- **确定性录制重放**：`--record <dir>` cassette。
- **stream_prefetch**：流式响应中预取并发安全工具。
- **诚实 gap 文档**：REVIEW_ISSUES.md 公开 17 个并发/资源隐患。

### 11.2 forgecode 独有
- **服务端语义搜索**：`sem_search` 工具 + workspace 向量索引（Forge Services API）。
- **数据生成**：`forge data` JSONL + schema 约束工具（批量 LLM 处理）。
- **Forge CI/CD**：`forge_ci` crate 程序化生成 GitHub Actions 工作流（ci/autofix/bounty/release）。
- **会话 HTML 导出**：`conversation_html` auto_dump。
- **文本补丁 gRPC 回退**：`use_text_patch_fallback`（forge.proto）。
- **声明式 Provider**：40+ provider.json，最丰富的模型供应商生态。
- **Custom Provider 内联**：`[[providers]]` 在 forge.toml。
- **VS Code 扩展自动安装**。
- **ZSH shell-plugin**：完成/键绑定/主题/调度器。

### 11.3 pi 独有
- **自扩展 TS Harness**：核心 7 工具，一切（plan/todos/MCP/子代理）皆扩展——最强的运行时扩展 API。
- **ExtensionAPI**：registerTool/Command/Shortcut/Flag/Provider/MessageRenderer/EntryRenderer + 30+ 事件 + EventBus 跨扩展通信。
- **运行时模块加载**：jiti（Node）/virtualModules（Bun），无需重启。
- **package.json `"pi"` 字段**：单包多资源（extensions/themes/skills/prompts）。
- **会话分支树**：fork/clone/navigateTree + branch_summary（最灵活的会话探索）。
- **Unix-socket IPC supervisor**：多实例 pi 管理（IDE/Radius 集成），非 HTTP 多租户。
- **Radius 云网关**：自有动态 provider 网关。
- **Kitty 键盘协议**：按键释放/重复检测。
- **项目信任模型**：明确不做权限，仅信任项目配置资源加载。
- **OTP/供应链加固**：save-exact + min-release-age + shrinkwrap 生命周期脚本白名单。

### 11.4 claude-code 独有
- **Plugin Marketplace**：`claude plugin install/uninstall` + `claude marketplace add`（生态分发）。
- **Coordinator/Swarm 模式**：COORDINATOR_MODE + workerAgent + team memory sync。
- **auto-dream 记忆**：后台跨会话记忆整合（autoDreamEnabled）+ MagicDocs（forked subagent 文档更新）。
- **Cron + RemoteTrigger**：PROACTIVE/KAIROS 主动触发 + GitHub webhooks + channels。
- **AI 分类器自动审批**：yoloClassifier/bashClassifier（2 阶段）+ async 抢先审批。
- **1M 上下文**：has1mContext + 白名单 + modelOverrides（Bedrock ARN）。
- **IDE bridge**：VS Code + JetBrains + Chrome 扩展（replBridge/jwtUtils/trustedDevice）。
- **输出样式**：Explanatory/Learning + 自由文本样式目录。
- **ToolSearch 延迟工具加载**：按需激活降低 prompt 体积。
- **StructuresOutput 结构化输出**工具。
- **语音输入 + Buddy 吉祥物**（feature-gated）。
- **statsig 动态配置 + GrowthBook feature flags**（Bun dead-code elimination）。
- **secureStorage 安全存储** + keychain 预取。
- **27+ Hooks + 4 Hook 类型**（command/prompt/http/agent）——最完备的自动化面。
- **claude ssh 远程部署** + `claude open <cc-url>` + `claude server` HTTP/unix 多租户。
- **Statsig 系统提示缓存策略**（claude_code_system_cache_policy）。

---

## 12. 优劣势对比汇总

### 12.1 各产品定位优劣

| 产品 | 核心优势 | 核心劣势 |
|---|---|---|
| **metacodes** | 单二进制低延迟；KG 记忆 + LSP 代码感知 + Swarm + Cron 一体化；C ABI 可嵌入；诚实 gap 文档 | 仅 3 provider；无 Bedrock/Vertex；Hooks 仅 5 事件；无 IDE 扩展；无 Plugin 分发 |
| **forgecode** | 40+ provider 生态最广；服务端语义搜索；数据生成 + CI/CD 工业化；MCP HTTP+OAuth | 权限仅 restricted 模式；无内置 KG/记忆层级；扩展偏配置非代码 |
| **pi** | 扩展 API 最强（产品即扩展）；运行时热加载；会话分支树最灵活；明确边界（不做 MCP/权限） | 核心极简（7 工具）；无内置子代理/plan/todo；无跨会话记忆；依赖扩展补齐 |
| **claude-code** | 能力最全最深（30+ 工具/27+ hooks/Swarm/Marketplace/IDE/1M）；商业级稳定；生态分发 | 仅 Anthropic 模型；闭源；功能冗余（feature flag 泛滥）；扩展偏声明非代码 |

### 12.2 共性设计（四者都做）

- **MCP 客户端**（pi 例外，明确放弃）
- **Skills 系统**（SKILL.md + frontmatter，基本对齐 agentskills.io / claude-code 规范）
- **Subagents 定义**（pi 例外）
- **文件工具四件套**：Read/Write/Edit/Glob+Grep
- **Bash 工具**（含后台/超时）
- **Plan 模式 + Todos**（pi 核心无，扩展补）
- **Worktree 隔离**（pi 例外）
- **流式 SSE + 工具调用解析 + 上下文压缩**
- **会话持久化 + 恢复**
- **CLAUDE.md / AGENTS.md 层级加载**
- **gitignore 尊重**
- **子代理并行执行**
- **成本追踪**

### 12.3 差异化设计（决定产品身份）

- **扩展范式**：metacodes=内核+标准协议；forgecode=配置驱动工业化；pi=扩展即产品；claude-code=声明式+生态分发。
- **记忆模型**：metacodes=KG 图谱；forgecode=远程向量；pi=无；claude-code=dream 整合。
- **权限深度**：claude-code>metacodes>forgecode>pi（无）。
- **模型广度**：forgecode(40+)>pi(37)>metacodes(3)>claude-code(1 系)。
- **Hooks 广度**：claude-code(27+)>pi(30+扩展)>metacodes(5)>forgecode(6)。
- **工具数量**：metacodes(41)>claude-code(30)>forgecode(16)>pi(7)。
- **会话结构**：pi(分支树)>forgecode(父子树)>metacodes/claude-code(线性+压缩投影)。

---

## 13. 选型建议（按场景）

| 场景 | 推荐 | 理由 |
|---|---|---|
| 嵌入式/单二进制/低延迟 | metacodes | <10ms 启动 + C ABI |
| 多 provider/多模型切换 | forgecode / pi | 40+/37 provider |
| 高度定制化扩展开发 | **pi** | 最强 ExtensionAPI + 运行时热加载 |
| 企业级安全 + 自动化 | **claude-code** | 沙箱+分类器+27 hooks+Marketplace |
| 跨会话知识沉淀 | metacodes（KG）/ claude-code（dream） | 图谱/整合 |
| 代码结构化感知 | metacodes（LSP CodeMap） | 唯一深度集成 |
| 批量数据处理/CI | forgecode | `forge data` + `forge_ci` |
| 会话探索/分支实验 | pi | 分支树最灵活 |
| 团队协作/Swarm | metacodes / claude-code | teammate/Coordinator |
| 仅 Anthropic 模型 + 最稳 | claude-code | 商业旗舰 |

---

## 附录 A：数据来源文件路径

- **metacodes**：`D:\works\github\cc-t2z\metacodes\src\`（agent_loop.zig、tools.zig、permission/、mcp/、skills/、swarm/、repl/、kg/、api/、daemon/、web/、sdk/）+ doc/ + REVIEW_ISSUES.md
- **forgecode**：`D:\works\github\forgecode\crates\`（forge_domain/forge_app/forge_services/forge_repo/forge_main/forge_config/forge_snaps/forge_walker/forge_ci 等）+ .forge/ + commands/ + shell-plugin/
- **pi**：`D:\works\github\pi\packages\`（agent/ai/coding-agent/tui/server/storage）+ .pi/
- **claude-code**：`D:\works\github\claude-code-main\src\`（tools/、commands/、services/mcp/、services/compact/、utils/permissions/、utils/settings/、utils/model/、coordinator/、memdir/、bridge/、entrypoints/sdk/）+ README.md

## 附录 B：能力点核查清单（防遗漏）

已覆盖能力维度（13 大类，80+ 子项）：
1. 插件/扩展（MCP/命令/Skills/Subagents/运行时 API/Hooks/Plugin 包/热重载/Settings 分层）
2. 工具系统（文件/搜索/Shell/后台/Web/Todo/子代理/Plan/Worktree/MCP/Skill/提问/记忆/定时/通知/发现/结构化/团队/数据/导出 + 定义/Schema/并发/超时/熔断/名修复）
3. 主循环（形态/入口/轮次/流式/预取/超限恢复/熔断/暂停恢复/中断注入/结果预算）
4. 系统提示（静态/动态/CLAUDE.md/缓存）
5. 上下文（压缩策略/触发/gitignore/读取限制/必读先验/落盘）
6. 模型（Provider 抽象/数量/自定义/Bedrock/OAuth/目录/别名/回退/推理/1M/截止）
7. 子代理（工具/内置/后台/并行/隔离/Swarm/总线/权限桥）
8. 权限（模式/规则/决策链/受保护路径/沙箱/逃逸防护/危险检测/分类器/持久化/脚本化/元数据）
9. UI（框架/Markdown/Diff/Vim/语音/图片/主题/状态栏/斜杠/Plan 审批/AskUser/后端/Agent 树/Pager/吉祥物）
10. 会话/记忆（存储/结构/恢复/多会话/跨会话/工具/层级/检查点/成本/事件/HTML/录制）
11. Hooks（事件数/类型/阻塞/重写/注入/来源/HTTP/LLM/定时/文件监听）
12. 独有能力（每产品 8-11 项）
13. 优劣/共性/差异/选型
