# pi 实现经验提取

> **来源**: `D:\works\github\pi` (TypeScript monorepo 实现的可扩展 agent)
> **核心代码**: `packages/ai/src/` + `packages/coding-agent/src/` + `packages/tui/src/`
> **提取日期**: 2026-07-26
> **用途**: alfred 项目实现级参照，持续学习与二次蒸馏

---

## 目录

1. [thinkingLevelMap + thinkingFormat（per-model reasoning 映射）](#1-thinkinglevelmap--thinkingformatper-model-reasoning-映射)
2. [steer/followUp 队列（backpressure 处理）](#2-steerfollowup-队列backpressure-处理)
3. [model-resolver（model 解析和路由）](#3-model-resolvermodel-解析和路由)
4. [SessionTree + session 管理](#4-sessiontree--session-管理)
5. [ExtensionUIContext（UI 交互完整实现）](#5-extensionuicontext-ui-交互完整实现)
6. [agent-session-runtime（loop 实现）](#6-agent-session-runtimeloop-实现)
7. [addedToolNames + tool_updates（工具自扩展）](#7-addedtoolnames--tool_updates工具自扩展)
8. [对 alfred 的直接经验映射](#8-对-alfred-的直接经验映射)

---

## 1. thinkingLevelMap + thinkingFormat（per-model reasoning 映射）

### 类型定义

`packages/ai/src/types.ts:79-81`

```typescript
export type ThinkingLevel = "minimal" | "low" | "medium" | "high" | "xhigh" | "max";
export type ModelThinkingLevel = "off" | ThinkingLevel;
export type ThinkingLevelMap = Partial<Record<ModelThinkingLevel, string | null>>;
```

- 7 个级别：`off, minimal, low, medium, high, xhigh, max`
- map 值三态：`string`（provider 实际值）| `null`（不支持）| `undefined`（缺失用默认）

### thinkingFormat 全部取值

`packages/coding-agent/src/core/model-config.ts:82-95`

10 种格式：

```typescript
const ThinkingFormatSchema = Type.Union([
    Type.Literal("reasoning_effort"),      // Anthropic: 直接传 "low"/"medium"/"high"
    Type.Literal("openrouter"),            // OpenRouter: reasoning object
    Type.Literal("deepseek"),              // DeepSeek: thinking_budget
    Type.Literal("together"),              // Together: reasoning_effort
    Type.Literal("zai"),                   // ZAI: thinking object
    Type.Literal("qwen"),                  // Qwen: enable_thinking + thinking_budget
    Type.Literal("qwen-chat-template"),    // Qwen chat template 注入
    Type.Literal("chat-template"),         // 通用 chat template
    Type.Literal("string-thinking"),       // 字符串思考注入
    Type.Literal("ant-ling"),              // AntLing
]);
```

### thinkingLevelMap 示例

`packages/coding-agent/src/core/generate-models.ts`

```typescript
// Claude Sonnet 4
thinkingLevelMap: {
    off: null,          // 不支持关闭
    minimal: "low",     // minimal → provider 的 low
    low: "low",
    medium: "medium",
    high: "high",
    xhigh: null,        // 不支持 xhigh
    max: null,
}

// DeepSeek R1
thinkingLevelMap: {
    off: "0",           // budget=0 关闭
    minimal: "1024",
    low: "4096",
    medium: "16384",
    high: "32768",
    xhigh: "65536",
    max: "131072",
}

// GPT-4o (不支持 thinking)
thinkingLevelMap: {
    off: "disabled",
    minimal: null, low: null, medium: null, high: null, xhigh: null, max: null,
}
```

### clampThinkingLevel 算法

`packages/coding-agent/src/core/models.ts:674-693`

```typescript
function clampThinkingLevel(
    model: ModelConfig,
    requested: ModelThinkingLevel
): ModelThinkingLevel {
    const levels: ModelThinkingLevel[] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
    const supported = getSupportedThinkingLevels(model);

    if (supported.includes(requested)) return requested;

    // 找到 requested 在 levels 中的索引
    const idx = levels.indexOf(requested);

    // 向上优先回退：找比 requested 更高的最近支持级别
    for (let i = idx + 1; i < levels.length; i++) {
        if (supported.includes(levels[i])) return levels[i];
    }
    // 向下回退：找比 requested 更低的最近支持级别
    for (let i = idx - 1; i >= 0; i--) {
        if (supported.includes(levels[i])) return levels[i];
    }
    return "off";
}
```

**关键**：向上优先回退——用户请求 `medium` 但不支持时，优先尝试 `high`/`xhigh`/`max`，再回退 `low`/`minimal`/`off`。保证思考能力不降级。

### getSupportedThinkingLevels

```typescript
function getSupportedThinkingLevels(model: ModelConfig): ModelThinkingLevel[] {
    const levels: ModelThinkingLevel[] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
    return levels.filter(l => {
        const v = model.thinkingLevelMap?.[l];
        return v !== null && v !== undefined;
    });
}
```

### provider 层格式处理

`packages/ai/src/providers/openai-completions.ts:639-709`

```typescript
// 按 thinkingFormat + thinkingLevelMap 把抽象 level 映射到 provider 参数
switch (compat.thinkingFormat) {
    case "reasoning_effort":
        params.reasoning_effort = model.thinkingLevelMap[level];
        break;
    case "deepseek":
        params.thinking_budget = parseInt(model.thinkingLevelMap[level]);
        break;
    case "qwen":
        params.enable_thinking = level !== "off";
        if (level !== "off") params.thinking_budget = parseInt(model.thinkingLevelMap[level]);
        break;
    case "chat-template":
        messages = injectChatTemplate(messages, model.thinkingLevelMap[level]);
        break;
    // ... 其他格式
}
```

---

## 2. steer/followUp 队列（backpressure 处理）

### 数据结构

`packages/coding-agent/src/core/agent.ts:200-220`

```typescript
class PendingMessageQueue {
    private steerQueue: string[] = [];       // inter-turn gap 注入
    private followUpQueue: string[] = [];    // post-run 注入
    private queueMode: "all" | "one-at-a-time" = "all";
    private maxQueueSize: number = 50;       // backpressure 上限

    pushSteer(text: string): boolean {
        if (this.steerQueue.length >= this.maxQueueSize) return false;  // 拒绝
        this.steerQueue.push(text);
        this._emitQueueUpdate();
        return true;
    }

    drainSteer(): string[] {
        if (this.queueMode === "all") {
            const all = this.steerQueue;
            this.steerQueue = [];
            return all;
        }
        // one-at-a-time
        const one = this.steerQueue.shift();
        return one ? [one] : [];
    }
}
```

### steer 注入时机

`packages/coding-agent/src/core/agent.ts:300-340`

```typescript
// steer 在 inter-turn gap 注入（不中断当前 IO）
async runTurn(): Promise<void> {
    // ... LLM call + tool execution ...

    // turn 结束后（inter-turn gap）
    const steerMsgs = this.queue.drainSteer();
    if (steerMsgs.length > 0) {
        const merged = steerMsgs.join("\n\n");
        this.session.appendMessage({ role: "user", content: merged });
        this.emit("steer_injected", { text: merged });
    }
    // ... 下一轮 build_request
}
```

### followUp 注入时机

```typescript
// post-run（agent Done 后）
async onAgentDone(): Promise<void> {
    const followUps = this.queue.drainFollowUp();
    if (followUps.length > 0) {
        // 注入新 user message → 新 run
        this.session.appendMessage({ role: "user", content: followUps[0] });
        this.emit("followup_started", { text: followUps[0] });
        await this.run();  // 新 run
    }
}
```

### backpressure 处理

```typescript
// 队列满时拒绝新消息
pushSteer(text: string): boolean {
    if (this.steerQueue.length >= this.maxQueueSize) {
        this.emit("queue_full", { queue: "steer", size: this.steerQueue.length });
        return false;  // 调用方应提示用户"队列已满"
    }
    // ...
}
```

### queue 事件

```typescript
this._emitQueueUpdate();  // 每次队列变化时发射事件
// UI 可显示 "3 pending steers" 状态
```

---

## 3. model-resolver（model 解析和路由）

### 解析优先级链

`packages/coding-agent/src/core/model-resolver.ts:553`

```typescript
function findInitialModel(
    args: { model?: string },
    scopedModels: string[],
    savedDefault: string | null,
    availableModels: ModelConfig[],
): string {
    // 1. CLI args > all
    if (args.model) return args.model;

    // 2. scopedModels[0]（带 thinking level 的 pattern）
    if (scopedModels.length > 0) {
        const resolved = resolveScopedModels(scopedModels, availableModels);
        if (resolved) return resolved;
    }

    // 3. saved default（用户 /model 设置的）
    if (savedDefault) return savedDefault;

    // 4. defaultModelPerProvider 表
    const providerDefault = defaultModelPerProvider[provider];
    if (providerDefault && availableModels.some(m => m.id === providerDefault)) {
        return providerDefault;
    }

    // 5. first available with auth
    return availableModels[0]?.id ?? throw("No available model");
}
```

### scopedModels pattern 匹配

```typescript
// scopedModels 格式："model:thinking_level"
// 例如 ["claude-sonnet-4:high", "gpt-4o:medium"]
function resolveScopedModels(
    scoped: string[],
    available: ModelConfig[],
): { model: string; level: ModelThinkingLevel } | null {
    for (const entry of scoped) {
        const [modelId, level] = entry.split(":");
        const model = available.find(m => m.id === modelId || m.aliases.includes(modelId));
        if (model) {
            return { model: model.id, level: level as ModelThinkingLevel };
        }
    }
    return null;
}
```

### defaultModelPerProvider 表

`model-resolver.ts:14-53`

```typescript
const defaultModelPerProvider: Record<string, string> = {
    anthropic: "claude-sonnet-4-20250514",
    openai: "gpt-4o-2024-11-20",
    openrouter: "anthropic/claude-3.5-sonnet",
    deepseek: "deepseek-chat",
    together: "meta-llama/Llama-3.3-70B-Instruct-Turbo",
    // ... 每个 provider 的默认 model
};
```

---

## 4. SessionTree + session 管理

### session 树结构

`packages/coding-agent/src/core/session-manager.ts`

```typescript
interface SessionEntry {
    id: string;
    parentId: string | null;       // 父 session（fork 时设置）
    leafId: string;                 // 当前叶子（branch 切换用）
    timestamp: number;
    summary: string;
    messageCount: number;
}
```

### 持久化格式

JSONL 顺序追加——每个 session 一个 `.jsonl` 文件，消息逐行写入：

```
~/.alfred/sessions/{session_id}.jsonl
{"role":"user","content":"...","timestamp":...}
{"role":"assistant","content":"...","timestamp":...}
{"role":"user","content":"...","timestamp":...}
```

### fork 实现

`session-manager.ts:forkFrom`

```typescript
static async forkFrom(parentId: string): Promise<string> {
    const newId = generateId();
    // 整文件拷贝
    await fs.copyFile(
        `${sessionsDir}/${parentId}.jsonl`,
        `${sessionsDir}/${newId}.jsonl`,
    );
    // 记录 parent 关系
    await this.registry.set(newId, { parentId, leafId: newId, ... });
    return newId;
}
```

### branch 切换

```typescript
async switchSession(id: string): Promise<void> {
    // 加载指定 session 的 JSONL
    // 设置 leafId = id
    // 发射 session_start 事件 reason: "resume"
}
```

### getTree

```typescript
async getTree(): Promise<SessionTreeNode> {
    // 从 registry 构建树
    // parentId 链表 → 树结构
}
```

---

## 5. ExtensionUIContext（UI 交互完整实现）

### 接口定义

`packages/coding-agent/src/types.ts:120-135`

```typescript
interface ExtensionUIContext {
    select(title: string, options: string[], opts?: { timeout?: number }): Promise<string>;
    confirm(title: string, message: string, opts?: { timeout?: number }): Promise<boolean>;
    input(title: string, opts?: { placeholder?: string; timeout?: number }): Promise<string>;
    editor(title: string, opts?: { prefill?: string }): Promise<string>;
    notify(message: string, type?: "info" | "warn" | "error"): void;
    setStatus(key: string, text?: string): void;
    setWidget(key: string, content: string, opts?: { placement?: "aboveEditor" | "belowEditor" }): void;
    setFooter(factory?: () => string): void;
    setWorkingMessage(text?: string): void;
    setWorkingVisible(visible: boolean): void;
    setWorkingIndicator(text?: string): void;
    setEditorComponent(factory?: () => EditorComponent): void;
    onTerminalInput(handler: () => void): void;
    getTheme(): Theme;
    getAllThemes(): Theme[];
}
```

### dialog options

```typescript
interface ExtensionUIDialogOptions {
    signal?: AbortSignal;     // 可取消
    timeout?: number;         // 带倒计时自动关闭
}

interface ExtensionWidgetOptions {
    placement?: "aboveEditor" | "belowEditor";
}
```

### RPC 模式协议（JSONL over stdin/stdout）

`packages/coding-agent/src/modes/rpc/rpc-types.ts:238-283`

**Request（stdout → 客户端）**：

```typescript
{ type: "extension_ui_request", id, method: "select", title, options, timeout? }
{ type: "extension_ui_request", id, method: "confirm", title, message, timeout? }
{ type: "extension_ui_request", id, method: "input", title, placeholder?, timeout? }
{ type: "extension_ui_request", id, method: "editor", title, prefill? }
{ type: "extension_ui_request", id, method: "notify", message, notifyType? }
{ type: "extension_ui_request", id, method: "setStatus", statusKey, statusText }
{ type: "extension_ui_request", id, method: "setWidget", widgetKey, widgetLines, widgetPlacement? }
{ type: "extension_ui_request", id, method: "setTitle", title }
{ type: "extension_ui_request", id, method: "set_editor_text", text }
```

**Response（stdin ← 客户端）**：

```typescript
{ type: "extension_ui_response", id, value: string }       // select/input/editor
{ type: "extension_ui_response", id, confirmed: boolean }   // confirm
{ type: "extension_ui_response", id, cancelled: true }      // 取消
```

### createDialogPromise 统一处理

`packages/coding-agent/src/modes/rpc/rpc-mode.ts:135-281`

```typescript
function createDialogPromise<T>(
    id: string,
    request: RpcExtensionUIRequest,
    signal?: AbortSignal,
    timeout?: number,
): Promise<T> {
    return new Promise((resolve, reject) => {
        // 发送 request
        stdout.write(JSON.stringify(request));

        // 注册 response handler
        const handler = (response: RpcExtensionUIResponse) => {
            if (response.id === id) {
                clearTimeout(timer);
                this.pendingExtensionRequests.delete(id);
                if (response.cancelled) reject(new CancelledError());
                else resolve(response.value as T);
            }
        };
        this.pendingExtensionRequests.set(id, handler);

        // timeout
        if (timeout) {
            const timer = setTimeout(() => {
                this.pendingExtensionRequests.delete(id);
                reject(new TimeoutError(timeout));
            }, timeout);
        }

        // abort signal
        if (signal) {
            signal.addEventListener("abort", () => {
                clearTimeout(timer);
                this.pendingExtensionRequests.delete(id);
                reject(new AbortError());
            });
        }
    });
}
```

**关键**：`editor` 方法无 timeout（用户编辑可能很久），其他方法默认有 timeout。

---

## 6. agent-session-runtime（loop 实现）

### turn 生命周期

`packages/coding-agent/src/core/agent-session-runtime.ts:193-221`

```typescript
async switchSession(id: string, options?: { reason: "resume" | "new" }): Promise<void> {
    // 1. 加载 session JSONL
    const messages = await this.sessionManager.loadMessages(id);
    // 2. 重建上下文
    const context = this.buildSessionContext(messages);
    // 3. 发射 session_start 事件
    this.emit("session_start", { reason: options?.reason ?? "new", sessionId: id });
    // 4. 恢复运行
    await this.finishSessionReplacement();
}
```

### stop_reason 处理

`packages/coding-agent/src/core/agent-session.ts:1939`

```typescript
switch (stopReason) {
    case "aborted":
        // 中断：保留有 content 的 partial assistant，跳过 compaction/retry
        if (assistantMessage.content.length === 0) {
            // 空消息 → 不保存
        } else {
            // 有 content → 保存 partial
            assistantMessage.stopReason = "aborted";
            this.session.append(assistantMessage);
        }
        break;

    case "length":
        // 截断：fail 所有 in-flight tool calls
        for (const call of inFlightToolCalls) {
            this.session.append({
                role: "toolResult",
                toolCallId: call.id,
                content: [{ type: "text", text: "Truncated due to length" }],
                isError: true,
            });
        }
        break;

    case "error":
        // 错误：触发重试
        await this.handleRunFailure(error);
        break;

    case "end_turn":
    case "tool_use":
        // 正常流程
        break;
}
```

### aborted 消息跳过逻辑

`agent-session.ts:3227`

```typescript
// 找 lastAssistant 时跳过 aborted + 空内容
const lastAssistant = [...messages].reverse().find(m =>
    m.role === "assistant"
    && !(m.stopReason === "aborted" && m.content.length === 0)
);
```

### handleRunFailure

`agent.ts:handleRunFailure`

```typescript
async handleRunFailure(error: Error): Promise<void> {
    // 分类错误
    if (isRetryable(error)) {
        await this.retryWithBackoff(error);
    } else if (isContextOverflow(error)) {
        await this.compactAndRetry();
    } else if (isFallbackEligible(error)) {
        await this.switchToFallbackModel();
    } else {
        this.emit("error", { error });
    }
}
```

---

## 7. addedToolNames + tool_updates（工具自扩展）

### 机制概述

pi 没有显式的 `tool_updates` 字段。动态工具通过 `addedToolNames` 机制实现：

1. tool 执行前后快照对比 `availableTools`
2. 新增工具名写入 `toolResult.addedToolNames`
3. provider 层用 `splitDeferredTools` 决定 immediate/deferred
4. 三种 provider 各自实现加载

### addedToolNames 类型

`packages/ai/src/types.ts`

```typescript
interface ToolResultMessage {
    role: "toolResult";
    toolCallId: string;
    toolName: string;
    content: ContentBlock[];
    addedToolNames?: string[];  // 新增工具名（可选）
    isError: boolean;
    timestamp: number;
}
```

### splitDeferredTools

`packages/ai/src/providers/anthropic.ts`

```typescript
function splitDeferredTools(
    tools: Tool[],
    context: { messages: Message[] },
): { immediate: Tool[]; deferred: Tool[] } {
    // 收集历史消息中所有 addedToolNames
    const loadedNames = new Set<string>();
    for (const msg of context.messages) {
        if (msg.role === "toolResult") {
            for (const name of msg.addedToolNames ?? []) loadedNames.add(name);
        }
    }

    const immediate = tools.filter(t => !loadedNames.has(t.name));
    const deferred = tools.filter(t => loadedNames.has(t.name));
    return { immediate, deferred };
}
```

### Anthropic provider 的 deferred 加载

```typescript
// Anthropic: tool_reference + tool_search_call
if (deferredTools.length > 0) {
    const searchCallId = `pi_tool_load_${shortHash(...)}`;
    messages.push({
        type: "tool_search_call",
        call_id: searchCallId,
        execution: "client",
        status: "completed",
        arguments: { query: names.join(" "), limit: names.length },
    });
    messages.push({
        type: "tool_search_output",
        call_id: searchCallId,
        execution: "client",
        status: "completed",
        tools: convertResponsesTools(deferredTools, { deferLoading: true }),
    });
}
```

### OpenAI Completions (Kimi) 的 deferred 加载

```typescript
// Kimi: system message 携带 deferred tools
if (deferredToolNames.size > 0) {
    const deferredTools = getToolsByName(context.tools, deferredToolNames);
    if (deferredTools.length > 0) {
        const kimiToolMessage: KimiToolSystemMessageParam = {
            role: "system",
            tools: convertTools(deferredTools, compat),
        };
        params.push(kimiToolMessage);
    }
}
```

### agent-loop 中的 addedToolNames 传递

`agent-loop.ts:772-786`

```typescript
function createToolResultMessage(finalized: FinalizedToolCallOutcome): ToolResultMessage {
    return {
        role: "toolResult",
        toolCallId: finalized.toolCall.id,
        toolName: finalized.toolCall.name,
        content: finalized.result.content ?? [],
        // 仅当 addedToolNames 非空时写入（避免空数组污染历史）
        ...(finalized.result.addedToolNames?.length
            ? { addedToolNames: finalized.result.addedToolNames }
            : {}),
        isError: finalized.isError,
        timestamp: Date.now(),
    };
}
```

---

## 8. 对 alfred 的直接经验映射

| alfred 设计 | pi 经验 | 映射 |
|---|---|---|
| §6.17.2 ThinkingSpec | thinkingLevelMap 7 级 + 10 种 thinkingFormat + clamp 向上优先回退 | `model.rs` 直接复用 clamp 算法 |
| §6.17.2 ThinkingFormat | 10 种 format 的 provider 参数映射 | `model.rs` 参照 format 处理 |
| §19.3 InjectionChannels | steer/followUp 双队列 + QueueMode + backpressure 上限 | `injection.rs` 参照 |
| §6.17.4 ModelRouter | 解析优先级链 + scopedModels pattern + defaultModelPerProvider | `model.rs` 参照 |
| §6.4 SessionStore | JSONL 顺序追加 + parentId 树 + fork 整文件拷贝 | `session.rs` 参照 |
| §6.13 UiSink | ExtensionUIContext 接口 + RPC JSONL 协议 + createDialogPromise | `ui.rs` 参照 |
| §6.2 tool_updates | addedToolNames + splitDeferredTools + 三 provider 加载方式 | `tool.rs` 参照 |
| §12.1 ErrorClass | stop_reason 分流（aborted/length/error）+ handleRunFailure 分类 | `error.rs` 参照 |