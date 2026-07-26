# claude-code 实现经验提取

> **来源**: `D:\works\github\claude-code-main\src` (TypeScript 实现的 Claude Code agent)
> **核心代码**: `services/tools/StreamingToolExecutor.ts` + `query.ts` + `compaction.ts` + `systemPrompt.ts` + `tools/`
> **提取日期**: 2026-07-26
> **用途**: alfred 项目实现级参照，持续学习与二次蒸馏

---

## 目录

1. [StreamingToolExecutor（流式只读工具并发执行）](#1-streamingtoolexecutor流式只读工具并发执行)
2. [Boundary cache（缓存失效策略）](#2-boundary-cache缓存失效策略)
3. [5-level compact（触发阈值和策略）](#3-5-level-compact触发阈值和策略)
4. [VERIFICATION_AGENT 完整实现](#4-verification_agent-完整实现)
5. [System prompt 完整内容](#5-system-prompt-完整内容)
6. [内置工具定义（input_schema）](#6-内置工具定义input_schema)
7. [Error recovery（7 continue + fallback model）](#7-error-recovery7-continue--fallback-model)
8. [AskUserQuestion + Permission dialog schema](#8-askuserquestion--permission-dialog-schema)
9. [对 alfred 的直接经验映射](#9-对-alfred-的直接经验映射)

---

## 1. StreamingToolExecutor（流式只读工具并发执行）

### 设计理念

`services/tools/StreamingToolExecutor.ts:34-39`

- 并发安全工具可与其他并发安全工具并行执行
- 非并发工具必须独占执行
- 结果按工具接收顺序缓冲并发射

### 数据结构

`StreamingToolExecutor.ts:19-32`

```typescript
type ToolStatus = 'queued' | 'executing' | 'completed' | 'yielded'
type TrackedTool = {
  id: string
  block: ToolUseBlock
  assistantMessage: AssistantMessage
  status: ToolStatus
  result?: ToolResult
  resultPromise?: Promise<ToolResult>
  isConcurrencySafe: boolean
  isReadOnly: boolean
}
```

### 执行逻辑

`StreamingToolExecutor.ts:100-180`

```typescript
// streaming 期间收到 ToolUseComplete 时：
1. 判断 isConcurrencySafe && isReadOnly
2. 若并发安全 → 立即异步执行（不等待 stream 结束）
3. 若非并发安全 → 加入 queued 列表，等 stream 结束后串行执行
4. 结果按接收顺序缓冲，不乱序
```

### isConcurrencySafe 判定

各工具自行声明：
- `Read` / `Glob` / `Grep` / `WebFetch` / `WebSearch`: `isConcurrencySafe: () => true` + `isReadOnly: () => true`
- `Bash`: `isReadOnly = isConcurrencySafe`（只读命令才并发，写命令串行）
- `Write` / `Edit` / `Agent`: `isConcurrencySafe: () => false`

### Bash 的 isReadOnly 动态判定

`tools/BashTool.tsx:readOnlyValidation`

```typescript
isReadOnly: () => true,  // 默认 true
// 但 checkPermissions 中动态判定：
// - 解析命令是否含写操作（> >> | rm mv cp mkdir 等）
// - 含写操作 → isConcurrencySafe = false
// - 只读命令（ls cat grep find）→ isConcurrencySafe = true
```

### 错误级联策略

只级联 Bash 错误，不级联 Read/WebFetch 错误——避免独立工具误杀。

---

## 2. Boundary cache（缓存失效策略）

### cache_control 设置

`services/claude.ts:buildSystemPromptBlocks`

```typescript
// system prompt 分两部分：
// 1. 静态前缀（INTRO~OUTPUT_EFFICIENCY）→ cache_control: ephemeral
// 2. 动态部分（ENV/PROJECT_CONTEXT/MEMORY等）→ 不缓存

// 哨兵分割
const SYSTEM_PROMPT_STATIC = `...静态前缀...`
const SYSTEM_PROMPT_DYNAMIC_BOUNDARY = '__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__'
const SYSTEM_PROMPT_DYNAMIC = `...动态部分...`

// cache_control 标记位置：静态前缀末尾
[
  { type: 'text', text: SYSTEM_PROMPT_STATIC, cache_control: { type: 'ephemeral' } },
  { type: 'text', text: SYSTEM_PROMPT_DYNAMIC },  // 无 cache_control
]
```

### tools 的 cache_control

```typescript
// tools 列表末尾也设 cache_control
tools[tools.length - 1].cache_control = { type: 'ephemeral' }
```

### cache break 检测

`services/claude.ts:checkCacheBreak`

```typescript
// 跨 turn 检测 cache 击穿
// 条件：cache_read_tokens < prefix_tokens * 0.95  且  差值 > 2000 tokens
// 即：实际缓存读取 < 预期的 95% 且差距 > 2000 tokens → 击穿告警
const breakRatio = 0.95;
const minBreakTokens = 2000;
if (usage.cache_read_input_tokens < expectedPrefixTokens * breakRatio
    && (expectedPrefixTokens - usage.cache_read_input_tokens) > minBreakTokens) {
    // cache break detected
    logCacheBreak(expectedPrefixTokens, usage.cache_read_input_tokens);
}
```

### 5% + 2000 tokens 双阈值

避免正常波动误报：5% 以内的差异可能是 tokenizer 差异，2000 tokens 以下不值得告警。

### section 缓存策略

```typescript
// systemPromptSection: 缓存的 section（静态）
// DANGEROUS_uncachedSystemPromptSection: 每 turn 重算的 section（动态）
// MCP 指令用 DANGEROUS_uncachedSystemPromptSection
```

---

## 3. 5-level compact（触发阈值和策略）

### 阈值公式

`services/compaction.ts` + `query.ts`

```typescript
const effective_window = context_window - max_output_tokens;  // 预留 output
// 注意：cc 预留 20K 给摘要输出（不是 max_output_tokens）

const auto_threshold = effective_window - 13000;      // auto compact
const warn_threshold = effective_window - 20000;       // warning（仅日志）
const error_threshold = effective_window - 20000;      // error（强 compact）
const block_threshold = effective_window - 3000;       // blocking（紧急）

// effective_window 20K 预留是关键：修"auto compact 失效"主因
```

### 五级降级

| 级别 | 触发条件 | 策略 |
|---|---|---|
| 1. microCompact | 单个 tool_result 体积大 | `clearToolResultAt(tool_use_id)` → stub 替换 |
| 2. compactWithSummary | `context_tokens > auto_threshold` | forked agent 9 段摘要 |
| 3. contextCollapse | compactWithSummary 仍不够 | 丢弃最早 N 条非任务锚消息 |
| 4. reactiveCompact | prompt-too-long 错误 | 强制 compactWithSummary |
| 5. keepRecent | reactiveCompact 失败 | 只保留最近 N 条 |

### compact prompt

`services/compaction.ts:forkedAgent`

```typescript
const COMPACT_PROMPT = `NO_TOOLS_PREAMBLE
你是一个对话摘要专家。请将以下对话摘要为 9 个部分：
1. 用户目标与意图
2. 已完成的工作
3. 关键决策与理由
4. 遇到的问题与解决方案
5. 重要文件与路径
6. API/工具使用模式
7. 待完成的任务
8. 关键约束与偏好
9. 其他重要信息

对话内容：
{messages}`;
```

**关键**：`NO_TOOLS_PREAMBLE` 必须放最前，防止 Sonnet 4.6+ 在 maxTurns=1 时浪费 turn 调用工具。

### 熔断器

3 次连续 compact 失败后停止重试，yield Error。

### contextCollapse 实现

`services/compaction.ts:contextCollapse`

```typescript
// 丢弃最早 N 条非任务锚消息（投影式，不删原始）
// N = 当前 tokens - auto_threshold 的消息数估算
```

---

## 4. VERIFICATION_AGENT 完整实现

### system prompt

`services/verification.ts`

```typescript
const VERIFICATION_SYSTEM_PROMPT = `You are a verification agent. Your sole purpose is to verify whether the task has been completed correctly.

You must:
1. Run the specified verification commands (tests, builds, lints)
2. Observe the actual output
3. Determine if the task is complete

You must NOT:
- Read code and assume it works (running commands is mandatory)
- Modify any files
- Use tools beyond verification

After running verification, output:
VERDICT: PASS
or
VERDICT: FAIL
followed by your reasoning.`;
```

### disallowedTools 白名单

```typescript
const VERIFICATION_DISALLOWED_TOOLS = [
    'Write', 'Edit', 'ApplyPatch', 'Bash',  // 禁止写/执行
    'Agent', 'Task',  // 禁止 spawn subagent
    'EnterPlanMode', 'ExitPlanMode',
    // 允许：Read, Glob, Grep（只读查看）
];
```

### VERDICT 解析

VERDICT 由模型自身读取（不是代码解析），主循环通过 `on_stop` hook 检查 assistant message 中是否包含 `VERDICT: PASS` 或 `VERDICT: FAIL`。

### spot-check 机制

主循环在 `end_turn + no tool_use` 时，若 `acceptance_spec.verification_agent == true`，spawn verification agent（subagent_depth=1），只读运行。

### 确定性检查 + LLM judge 组合

```typescript
// 1. 确定性硬门（并行）→ 任何 Fail → veto → inject feedback → 继续 loop
// 2. 全 Pass → verification_agent? → VERDICT
// 3. judge? → LLM judge（非 veto，仅参考）
// 4. 综合 Pass → yield Done(evidence)
```

---

## 5. System prompt 完整内容

### section 列表与顺序

`services/systemPrompt.ts`

```
[STATIC — cacheScope: global]
  INTRO → ROLE → DOING_TASKS → ACTIONS → TONE → OUTPUT_EFFICIENCY

[DYNAMIC — cacheScope: session]
  ENV → PROJECT_CONTEXT → MEMORY_RECALL → TASK_FRONTIER → GOAL
  → PLAN_INSTRUCTIONS(if plan mode) → SESSION_GUIDANCE

[TOOLS — cacheScope: session + deferred]
  IMMEDIATE_TOOLS → DEFERRED_TOOLS(仅名称)
```

### section 内容

`services/systemPrompt.ts:sections`

- **INTRO**: "You are Claude Code, Anthropic's official CLI for Claude."
- **ROLE**: "You are an interactive CLI tool that helps users with software engineering tasks..."
- **DOING_TASKS**: "When working on tasks, follow these principles: 1. Use instructions in CLAUDE.md... 2. Follow the user's language... 3. Verify changes..."
- **ACTIONS**: "You have access to tools: Read, Write, Edit, Bash, Glob, Grep..."
- **TONE**: "Be concise, direct, and helpful. Avoid unnecessary explanations..."
- **OUTPUT_EFFICIENCY**: "Minimize output tokens. Don't repeat information..."
- **ENV**: cwd, git status, platform, date, timezone
- **SESSION_GUIDANCE**: 运行时 flags（plan mode, verification, skills）

### cache_control 标记

静态前缀末尾 + tools 列表末尾，均 `cache_control: { type: 'ephemeral' }`。

---

## 6. 内置工具定义（input_schema）

### Read 工具

`tools/FileReadTool.tsx:fullInputSchema`

```json
{
    "name": "Read",
    "description": "Reads a file from the local filesystem...",
    "input_schema": {
        "type": "object",
        "properties": {
            "file_path": { "type": "string", "description": "The absolute path to the file to read" },
            "offset": { "type": "integer", "description": "The line number to start reading from (1-based)" },
            "limit": { "type": "integer", "description": "The number of lines to read" }
        },
        "required": ["file_path"]
    }
}
```

### Bash 工具

`tools/BashTool.tsx:fullInputSchema`

```json
{
    "name": "Bash",
    "description": "Executes a given bash command...",
    "input_schema": {
        "type": "object",
        "properties": {
            "command": { "type": "string", "description": "The bash command to execute" },
            "timeout": { "type": "number", "description": "Optional timeout in ms" },
            "run_in_background": { "type": "boolean", "description": "Run in background" }
        },
        "required": ["command"]
    }
}
```

### 大结果落盘

`tools/toolResultStorage.ts`

```typescript
const MAX_TOOL_RESULT_BYTES = 400 * 1024;  // 400KB
const MAX_MESSAGE_BUDGET = 200 * 1024;     // 200KB 单消息预算

// 超限 → 落盘 session 临时目录
// 返回 preview: head + tail 在 newline 边界截断
// + 引用路径供后续读取
```

### 工具并发安全标记

| 工具 | isReadOnly | isConcurrencySafe |
|---|---|---|
| Read | ✅ | ✅ |
| Glob | ✅ | ✅ |
| Grep | ✅ | ✅ |
| WebFetch | ✅ | ✅ |
| WebSearch | ✅ | ✅ |
| Bash | 动态判定 | = isReadOnly |
| Write | ❌ | ❌ |
| Edit | ❌ | ❌ |
| Agent | ❌ | ❌ |

---

## 7. Error recovery（7 continue + fallback model）

### 7 continue 点

`services/query.ts`

| 编号 | 名称 | 触发 | 行为 |
|---|---|---|---|
| 1 | inter-turn gap | 每轮开始 | drain steer, compact, build request |
| 2 | verification gate | end_turn + acceptance | verify → Done/continue |
| 3 | stop-blocked | on_stop Block | inject reason |
| 4 | force-continue | on_stop ForceContinue | 强制继续 |
| 5 | max-tokens | MaxTokens | inject "Continue" |
| 6 | tool-dispatch | has_pending_tool_use | 串行执行工具 |
| 7 | error-recovery | Error/refusal | 分类降级 |

### 529 fallback 策略

```typescript
// 529 × 3 → 切 fallback model
const MAX_529_RETRIES = 3;
if (error529Count >= MAX_529_RETRIES && fallback_model) {
    switchToFallbackModel();
    // 重新 stream
}
```

### streaming → non-streaming 降级

```typescript
// streaming 失败（529/404/watchdog）→ non-streaming fallback
// 注意：降级会导致双重工具执行（inc-4258），需要 discard() 机制
// streaming 529 计入 non-streaming 预算
```

### 指数退避

`services/withRetry.ts:getRetryDelay`

```typescript
function getRetryDelay(attempt: number, retryAfter?: number): number {
    // Retry-After 优先
    if (retryAfter) return retryAfter * 1000;
    // 指数退避 + 25% jitter
    const base = 500;       // 500ms
    const cap = 32000;      // 32s
    const delay = Math.min(cap, base * Math.pow(2, attempt));
    const jitter = delay * 0.25 * (Math.random() * 2 - 1);  // ±25%
    return delay + jitter;
}
```

### withhold 机制

错误不立即泄漏给 SDK caller/UiSink，先尝试恢复。恢复失败才 yield `AgentEvent::Error`。

---

## 8. AskUserQuestion + Permission dialog schema

### AskUserQuestion input schema

`tools/AskUserQuestionTool.tsx`

```json
{
    "name": "AskUserQuestion",
    "description": "Ask the user one or more questions...",
    "input_schema": {
        "type": "object",
        "properties": {
            "questions": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "header": { "type": "string", "maxLength": 12 },
                        "question": { "type": "string" },
                        "options": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "label": { "type": "string", "maxLength": 30 },
                                    "description": { "type": "string" }
                                },
                                "required": ["label", "description"]
                            },
                            "minItems": 2,
                            "maxItems": 4
                        },
                        "multiSelect": { "type": "boolean" }
                    },
                    "required": ["header", "question", "options"]
                },
                "minItems": 1,
                "maxItems": 4
            }
        },
        "required": ["questions"]
    }
}
```

### Bash Permission Options

`components/permissions/bashToolUseOptions.tsx`

```typescript
type BashToolUseOption = 'yes' | 'yes-apply-suggestions' | 'yes-prefix-edited'
    | 'yes-classifier-reviewed' | 'no';

// 选项列表：
1. Yes（简单确认）
2. Yes, and don't ask again for [prefix]（可编辑前缀规则，如 npm run:*）
3. Yes, and apply suggestions（Haiku 生成的建议）
4. No（简单拒绝）
```

### File Permission Options

`components/permissions/permissionOptions.tsx`

```typescript
type PermissionOption =
    | { type: 'accept-once' }
    | { type: 'accept-session', scope?: 'claude-folder' | 'global-claude-folder' }
    | { type: 'reject' };

// 选项列表：
1. Yes（accept-once）
2. Yes, and don't ask again for this project（accept-session, claude-folder）
3. Yes, allow all edits during this session（accept-session, shift+tab）
4. Yes, allow reading from {dir}/ during this session
5. No（reject）
```

### ExitPlanMode Options

`tools/ExitPlanModeV2Tool.tsx`

```typescript
// 非 teammate：要求用户确认
checkPermissions(input, context) {
    return { behavior: 'ask', message: 'Exit plan mode?' };
}
// teammate 模式：通过 mailbox 发送 plan_approval_request
```

---

## 9. 对 alfred 的直接经验映射

| alfred 设计 | claude-code 经验 | 映射 |
|---|---|---|
| §7.2 continue 6 tool-dispatch | StreamingToolExecutor 并发安全判定 + 顺序缓冲 | `agent_loop.rs` 参照 |
| §8.3 boundary 哨兵 | `__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__` + cache_control 位置 | `prompt.rs` 直接复用 |
| §8 Prompt section | section 列表 + 实际文本内容 | `prompt.rs` 参照文本 |
| §10.6 五级 compact | 阈值公式 + 20K 预留 + NO_TOOLS_PREAMBLE + 熔断器 | `compact.rs` 完整复用 |
| §15 VerificationAgent | system prompt + disallowedTools + VERDICT 协议 | `verification.rs` 参照 |
| §6.2 Tool schema | input_schema 格式 + isConcurrencySafe/isReadOnly 双字段 | `tool.rs` 参照 |
| §12.2 重试策略 | base=500ms, cap=32s, 25% jitter, Retry-After 优先 | `error.rs` 直接复用 |
| §12.4 fallback model | 529×3 → fallback + streaming→non-streaming 降级 | `error.rs` 参照 |
| §6.13.3 PermissionAsk | bash/file permission options + accept-session scope | `ui.rs` 参照 |
| §6.13.4 UserQuestion | AskUserQuestion schema (header/question/options/multiSelect) | `ui.rs` 直接复用 |
| §11.3 大结果落盘 | 400KB 阈值 + 200KB 预算 + newline 截断 | `tool.rs` 参照 |