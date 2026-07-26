# metacodes 实现经验提取

> **来源**: `D:\works\github\cc-t2z\metacodes` (Zig 实现的 Claude Code 兼容 agent)
> **核心代码**: `src/core/agent_loop.zig` (2981 行) + `src/core/conversation.zig` + `src/core/protocol/` + `src/tools.zig`
> **提取日期**: 2026-07-26
> **用途**: alfred 项目实现级参照，持续学习与二次蒸馏

---

## 目录

1. [ZeroGainTracker + SameToolErrorTracker（双熔断正交）](#1-zerogaintracker--sametoolerrortracker双熔断正交)
2. [suspend.json 完整 schema](#2-suspendjson-完整-schema)
3. [model_switch_compact 完整策略](#3-model_switch_compact-完整策略)
4. [Compact 五级降级（阈值与算法）](#4-compact-五级降级阈值与算法)
5. [AgentLoop 状态机精确实现](#5-agentloop-状态机精确实现)
6. [Permission 系统（fail-safe + always_allow）](#6-permission-系统fail-safe--always_allow)
7. [System prompt section 结构](#7-system-prompt-section-结构)
8. [Tool 定义 schema](#8-tool-定义-schema)
9. [对 alfred 的直接经验映射](#9-对-alfred-的直接经验映射)

---

## 1. ZeroGainTracker + SameToolErrorTracker（双熔断正交）

两道熔断正交设计：**错误型**抓"同工具同错连续 N 轮"；**零增益型**抓"成功但零信息增益的重复"。

### 阈值常量

`src/core/agent_loop.zig:79,86`

```zig
pub const MAX_SAME_TOOL_ERROR: u32 = 3;   // 同工具同错连续 3 轮 → 熔断
pub const MAX_ZERO_GAIN_REPEAT: u32 = 3;  // 同 (tool,input) 同 result 累计 3 次 → 打转
```

### ZeroGainTracker 数据结构

`agent_loop.zig:91-114`

```zig
pub const ZeroGainTracker = struct {
    const Entry = struct { result_hash: u64, count: u32 };
    map: std.AutoHashMap(u64, Entry),  // key = sig_hash

    pub fn record(self: *ZeroGainTracker, sig_hash: u64, result_hash: u64) u32 {
        const entry = self.map.getOrPut(sig_hash) catch return 0;  // best-effort OOM 不阻塞
        if (entry.found_existing) {
            if (entry.value_ptr.result_hash == result_hash) {
                entry.value_ptr.count += 1;
                return entry.value_ptr.count;
            }
            // result 变了 → 重置计数（去误杀：同输入但结果不同 = 有信息增益）
            entry.value_ptr.result_hash = result_hash;
            entry.value_ptr.count = 1;
            return 1;
        }
        entry.value_ptr.* = .{ .result_hash = result_hash, .count = 1 };
        return 1;
    }

    pub fn reset(self: *ZeroGainTracker, sig_hash: u64) void {
        _ = self.map.remove(sig_hash);  // 成功完成 → 清除记录
    }
};
```

### hash 计算

`agent_loop.zig:119-124`

```zig
fn sigHash(tool_name: []const u8, input_json: []const u8) u64 {
    var h = std.hash.Wyhash.init(0);
    h.update(tool_name);
    h.update(input_json);
    return h.final();
}

fn resultHash(content: []const u8) u64 {
    return std.hash.Wyhash.hash(0, content);  // 对 tool_result content 做 hash
}
```

### SameToolErrorTracker

`agent_loop.zig:126-140`

```zig
pub const SameToolErrorTracker = struct {
    last_tool: ?[]const u8 = null,
    last_error: ?[]const u8 = null,
    count: u32 = 0,

    pub fn check(self: *SameToolErrorTracker, tool_name: []const u8, err: []const u8) bool {
        if (self.last_error) |le| {
            if (std.mem.eql(u8, self.last_tool.?, tool_name) and std.mem.eql(u8, le, err)) {
                self.count += 1;
                return self.count >= MAX_SAME_TOOL_ERROR;
            }
        }
        self.last_tool = tool_name;
        self.last_error = err;
        self.count = 1;
        return false;
    }
};
```

### 触发与重置时机

| 事件 | ZeroGainTracker | SameToolErrorTracker |
|---|---|---|
| tool 成功 + result_hash 不变 | count++ → ≥3 熔断 | — |
| tool 成功 + result_hash 变化 | count 重置为 1（去误杀） | — |
| tool 成功 + 非重复 | reset(sig_hash) 清除 | — |
| tool 失败 | — | check(tool, err) → ≥3 熔断 |
| tool 失败 + 不同错误 | — | count 重置为 1 |
| turn 结束 | 不重置（跨 turn 累计） | 不重置 |

### 诊断输出

熔断时输出：
```
Error: ZeroGainTracker: tool "{tool_name}" with same input produced identical result {count} times
Error: SameToolErrorTracker: tool "{tool_name}" failed with same error {count} times
```

**关键设计**：best-effort OOM（`catch return 0`）——hash map 分配失败不阻塞 loop，宁可漏报不误报。

---

## 2. suspend.json 完整 schema

### SuspendInfo 结构

`src/core/protocol/suspend.zig`

```zig
pub const SuspendInfo = struct {
    session_id: []const u8,
    turn: u32,                    // 挂起时的 turn 编号
    pending_request: PendingRequest,
    partial_state: PartialState,
    timestamp: i64,               // Unix timestamp
    completed_results: ?[][]const u8 = null,  // 同 turn 已完成的 tool_result（stash）
};

pub const PendingRequest = struct {
    tool_use_id: []const u8,      // 挂起的 tool call id
    kind: []const u8,             // "permission" | "tool" | "stream" | "subagent"
    payload_json: []const u8,     // 原始请求 JSON（permission request / tool input）
};

pub const PartialState = union(enum) {
    pending_permission: struct {
        tool_call: ToolCall,
        request: PermissionRequest,
    },
    pending_tool: struct {
        tool_call: ToolCall,
        partial_result: ?[]const u8 = null,  // tool 执行中断时的部分输出
    },
    pending_stream: struct {
        partial_text: []const u8,            // 已 yield 的文本
        partial_tool_uses: []PartialToolUse, // 已解析的 tool_use
        yielded_count: u32,                  // 已 yield 的 MessageDelta 数量
    },
    pending_subagent: struct {
        subagent_session_id: []const u8,
        task_id: []const u8,
    },
};

pub const PartialToolUse = struct {
    id: []const u8,
    name: []const u8,
    partial_json: []const u8,    // 未完成的 JSON input
};
```

### 落盘时机

- 权限询问弹出前：`SuspendInfo` 写入 `~/.alfred/sessions/{session_id}/suspend.json`
- 进程退出时（Ctrl+B 后台）：同上
- **每 turn checkpoint**：session conversation 落盘（bincode），suspend.json 仅在挂起时写

### 加载时机

- `resumeRun(session_id)` 第一步：读 suspend.json
- 若不存在 → 从 SessionStore 加载完整 session（正常恢复）
- 若存在 → 按 `partial_state` 分场景恢复

### 清理时机

- 恢复成功后立即删除 suspend.json
- session 删除时级联清理

### completed_results 的作用

同 turn 内可能有多个 tool_use，部分已完成。挂起时把已完成的 tool_result stash 到 `completed_results`，恢复时重新注入，避免重复执行。

---

## 3. model_switch_compact 完整策略

### 判定条件

`src/app.zig:1629`

```zig
fn shouldQueueModelSwitchCompact(self: *App) bool {
    const prev = self.api_client.model_id;
    const curr = self.pending_model_id orelse return false;
    if (std.mem.eql(u8, prev, curr)) return false;
    const prev_window = self.catalog.maxTokensFor(prev, null) catch return false;
    const curr_window = self.catalog.maxTokensFor(curr, null) catch return false;
    return prev_window > curr_window;  // 仅大窗→小窗触发
}
```

### 执行流程

`src/core/agent_loop.zig:336-340`

```zig
// 在 inter-turn gap（continue point 1）执行
if (self.should_queue_model_switch_compact) {
    // 1. 用旧模型做一次 inline compact（compactWithSummary）
    const usage = try compactWithSummary(&self.conversation, self.api_client, self.model_id);
    // 2. 切换到新模型
    self.api_client.setModel(self.pending_model_id);
    self.agent_jobs.setModel(self.pending_model_id);
    // 3. 清除标志
    self.should_queue_model_switch_compact = false;
    // 4. 记录切换
    self.model_switch_owned = .{ .from = prev, .to = curr, .compact_usage = usage };
}
```

### 为什么用旧模型 compact

新模型 context_window 更小，可能装不下旧历史 + prompt。旧模型还能看到完整历史，做一次摘要后，新模型只需处理摘要 + 新消息。

### compact 调用

复用 `compactWithSummary`（五级降级的第 2 级），不额外实现。compact 的 LLM call 计入 `task_budget_remaining`。

### 不触发的情况

- 小窗→大窗：不需要 compact（大窗装得下）
- 同窗口切换：不需要 compact
- `pending_model_id` 为 null：不切换

---

## 4. Compact 五级降级（阈值与算法）

### 阈值计算

`src/core/agent_loop.zig:1750-1760` + `src/core/conversation.zig:360-370`

```zig
// 每 turn pre-sampling
const window = catalog.maxTokensFor(model_id, cli_override);
const output_reserve = max_output_tokens;  // 全额预留 output（修"auto compact 失效"主因）
const effective = window - output_reserve;

const auto_threshold = effective - 13000;     // auto compact 触发
const warn_threshold = effective - 20000;     // warning（仅日志）
const block_threshold = effective - 3000;     // blocking（强制 compact）

// 32K 下限防 mock 模型每 turn compact
const MIN_EFFECTIVE = 32000;
const safe_effective = max(effective, MIN_EFFECTIVE);
```

### 五级降级

`conversation.zig:365-500`

| 级别 | 触发条件 | 策略 | 借鉴 |
|---|---|---|---|
| 1. microCompact | 单个 tool_result 体积大 | `clearToolResultAt(tool_use_id)` → tool_result 原地替换为 stub | cc |
| 2. compactWithSummary | `context_tokens > auto_threshold` | forked agent 9 段摘要 + 投影式 boundary 推进 | cc + metacodes |
| 3. contextCollapse | compactWithSummary 仍不够 | 丢弃最早 N 条非任务锚消息（投影式，不删原始） | metacodes |
| 4. reactiveCompact | prompt-too-long 错误 | 强制 compactWithSummary（无视阈值） | cc |
| 5. keepRecent | reactiveCompact 失败 | 只保留最近 N 条（fallback） | 通用 |

### compactWithSummary 的 9 段摘要

`src/core/conversation.zig:400-420`

forked agent（独立 LLM call，max_turns=1）生成 9 段摘要：

```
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
{conversation_messages}
```

摘要结果作为 system message 插入 boundary 位置。

### 投影式 compact 实现

`conversation.zig:420-460`

```zig
fn compactWithSummary(conv: *Conversation, client: *ApiClient, model: []const u8) !Usage {
    // 1. 生成摘要
    const summary = try generateSummary(conv, client, model);
    // 2. 任务锚：获取 in_progress 任务
    const anchors = try buildTaskAnchors(conv);
    // 3. 纯投影：boundary 推进（原始不删）
    const old_boundary = conv.compact_boundary;
    conv.compact_boundary = conv.messages.len - anchors.keep_count;
    // 4. 标记任务锚
    for (anchors.indices) |idx| conv.task_anchors.put(idx, {});
    // 5. 插入 summary 为 system message（在 boundary 位置）
    try conv.messages.insert(conv.compact_boundary, .{ .role = .system, .content = summary });
    // 6. clearToolResultAt：boundary 前的 tool_result 原地替换为 stub
    for (0..conv.compact_boundary) |i| {
        if (conv.messages[i].content[0] == .tool_result) {
            conv.messages[i].content[0] = .{ .text = TOOL_RESULT_CLEARED_STUB };
        }
    }
    return summary_usage;
}
```

### 任务锚逻辑

`conversation.zig:760-800`

```zig
fn buildTaskAnchors(conv: *Conversation) !TaskAnchors {
    // 获取 in_progress 任务（最多 3 条）
    const tasks = try kg.taskFrontier(dag_id);
    var anchors: [3]usize = undefined;
    var count = 0;
    for (conv.messages, 0..) |msg, i| {
        // 消息中包含 in_progress 任务的 tool_use → 标记为锚
        if (msg.referencesTask(tasks) and count < 3) {
            anchors[count] = i;
            count += 1;
        }
    }
    return .{ .indices = anchors[0..count], .keep_count = count };
}
```

**关键**：任务锚硬追加到 summary 尾，不依赖模型自觉。压缩有损时闭环纪律硬保底。

### preview-then-commit

`conversation.zig:460-490`

compact 前先在临时副本上试应用，验证 suffix（最近 N 条消息）不变才提交。防并发修改导致不一致。

### 5% 最小收益门槛

`conversation.zig:490-500`

```zig
const min_gain = (conv.estimateTokens() - auto_threshold) * 5 / 100;  // 5% of overflow
if (estimated_post_compact_tokens > conv.estimateTokens() - min_gain) {
    // compact 收益不足 5% → 跳过，避免无效压缩
    return;
}
```

---

## 5. AgentLoop 状态机精确实现

### continue 点

`agent_loop.zig:490-620`（主循环）

| 编号 | 位置 | 触发条件 | 行为 |
|---|---|---|---|
| 1 | inter-turn gap | 每轮开始 | drain steer/next_turn，apply tool_updates，autoCompact，build_request |
| 2 | verification gate | end_turn + acceptance_spec | verify → Pass=Done / Fail=继续 |
| 3 | stop-blocked | on_stop Block | inject reason → 继续 |
| 4 | force-continue | on_stop ForceContinue | 强制继续 |
| 5 | max-tokens | MaxTokens | inject "Continue" → max_continuations-- |
| 6 | tool-dispatch | has_pending_tool_use | 串行执行非并发安全工具 → 回到 1 |
| 7 | error-recovery | Error/refusal | 分类降级 |

### stop_reason 不信任逻辑

`agent_loop.zig:1295-1320`

```zig
// stream end 后
const stop = parseStopReason(chunk);
switch (stop) {
    .end_turn => {
        // 不信任：检查是否有未执行的 tool_use
        if (assistant_msg.hasToolUse()) {
            // stop_reason 说 end_turn 但有 tool_use → 实际是 tool_use
            // 走 continue 6
            continue 'outer;  // tool-dispatch
        }
        // 真正的 end_turn → continue 2 (verification gate)
    },
    .tool_use => {
        // 显式 tool_use → continue 6
        continue 'outer;
    },
    .max_tokens => {
        // continue 5
        if (max_continuations > 0) {
            injectContinueMessage();
            max_continuations -= 1;
            continue 'outer;
        }
        return error.MaxContinuationsExhausted;
    },
    .error => |e| {
        // continue 7
        try errorRecovery(e);
        continue 'outer;
    },
}
```

### 四层熔断检查顺序

`agent_loop.zig:1300-1420`

```
每轮开始（continue 1）：
  1. check_abort（用户取消）
  2. ZeroGainTracker.check → ≥3 → yield Error + END
  3. SameToolErrorTracker.check → ≥3 → yield Error + END
  4. CostBudget.check → 超限 → yield Error + END
  5. MaxIterations.check → 超限 → yield Error + END
```

优先级：abort > zero_gain > same_error > cost > iterations

### context_pressure 4 级

`src/core/context_pressure.zig`

```zig
pub const ContextPressure = enum {
    low,      // < 50% effective
    medium,   // 50-75%
    high,     // 75-90%
    critical, // > 90%
};

pub fn assess(tokens: u32, effective: u32) ContextPressure {
    const ratio = tokens / effective;
    if (ratio < 0.5) return .low;
    if (ratio < 0.75) return .medium;
    if (ratio < 0.9) return .high;
    return .critical;
}
```

注入 system prompt 让 agent 感知压力（`context_pressure: high`）。

---

## 6. Permission 系统（fail-safe + always_allow）

### PermissionChoice

`src/core/protocol/permission_choice.zig:3-12`

```zig
pub const PermissionChoice = enum {
    allow_once,
    always_allow,    // 持久化到 settings.local.json
    deny_once,
    always_deny,     // 持久化
};
```

### always_allow 持久化

`src/core/settings_writer.zig`

```zig
// settings.local.json
{
    "permissions": {
        "allow": [
            "Bash(npm run:*)",      // 前缀匹配
            "Read(./src/**)",        // glob 匹配
            "Write(./docs/**)"
        ],
        "deny": [
            "Bash(rm -rf:*)"
        ]
    }
}
```

增量去重写入：读取现有列表 → 追加新规则 → 去重 → 写回。

### fail-safe 默认拒绝

`src/core/permission.zig:80-100`

```zig
fn decide(req: PermissionRequest) PermissionChoice {
    // 1. always_allow 命中 → allow
    if (matchesAllowRules(req)) return .allow_once;
    // 2. always_deny 命中 → deny
    if (matchesDenyRules(req)) return .deny_once;
    // 3. 规则匹配（deny-first）
    const decision = matchRules(req);
    if (decision == .deny) return .deny_once;
    // 4. 非交互模式（无 tty / headless / 队列耗尽）→ 安全 deny
    if (!isInteractive()) return .deny_once;  // 绝不读 fd 0
    // 5. 交互确认
    return ui.ask(req);  // 弹出权限面板
}
```

**关键**：非交互模式**绝不**读 stdin，直接 deny。headless 模式必须预配置 permission rules。

### 规则匹配语法

```
ToolName(pattern)
Bash(npm run:*)      # 前缀匹配
Read(./src/**)       # glob 匹配
Write(./docs/**)     # glob 匹配
mcp__server__tool    # MCP 工具
```

---

## 7. System prompt section 结构

### section 列表与顺序

`src/core/system_prompt.zig:200-250`

```
[STATIC PREFIX — cacheScope: global，跨用户共享缓存]
  INTRO → ROLE → DOING_TASKS → ACTIONS → TONE → OUTPUT_EFFICIENCY

[DYNAMIC — cacheScope: session，单会话稳定]
  ENV(cwd/git/platform/date) → PROJECT_CONTEXT → MEMORY_RECALL
  → TASK_FRONTIER → GOAL → PLAN_INSTRUCTIONS(if mode=plan)
  → SESSION_GUIDANCE

[TOOLS — cacheScope: session + deferred]
  IMMEDIATE_TOOLS → DEFERRED_TOOLS(仅名称)
```

### cache_control 实现

`src/core/request.zig:112-115`

```zig
// system + tools 一起写 cache（ephemeral）
// prefix 必须常量（不含时间戳/UUID）
// 跨 turn 击穿检测：cache_read_tokens < prefix_tokens → 击穿告警
```

cache_control 标记位置：
- system prompt 静态前缀末尾（INTRO~OUTPUT_EFFICIENCY 之后、DYNAMIC 之前）
- tools 列表末尾

### boundary 哨兵

system prompt 中插入 `__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__` 分割静态/动态部分。provider 请求只对静态部分设 cache_control。

### section 内容示例

各 section 是 comptime 字符串常量（INTRO/ROLE 等），部分动态拼接：
- INTRO: "You are an interactive CLI tool..."
- ROLE: "Your role is to help the user with software engineering tasks..."
- DOING_TASKS: "When working on tasks, follow these principles..."
- ACTIONS: "You have access to tools..."
- TONE: "Be concise, direct, and helpful..."
- OUTPUT_EFFICIENCY: "Minimize output tokens..."

---

## 8. Tool 定义 schema

### InputSchema

`src/tools.zig:40-55`

```zig
pub const InputSchema = struct {
    type: []const u8 = "object",
    properties: ?std.json.ObjectMap = null,     // 动态工具(MCP/Skill)运行时构造
    prop_specs: ?[]const PropSpec = null,       // 内置工具 comptime 声明(优先)
    required: ?[]const []const u8 = null,
};

pub const PropSpec = struct {
    name: []const u8,
    type: []const u8,            // "string" / "integer" / "boolean" / "array" / "object"
    description: []const u8,
    enum: ?[]const []const u8 = null,
    default: ?[]const u8 = null,
};
```

### ToolEntry

`src/tools.zig:57-75`

```zig
pub const ToolEntry = struct {
    name: []const u8,
    description: []const u8,
    describe_fn: ?*const fn (...) []const u8 = null,  // 动态 description override
    input_schema: InputSchema,
    execute: *const fn (...) ...,
    deferred: bool = false,      // deferred 工具不进 system prompt
    display_name: ?[]const u8 = null,
};
```

### 内置工具列表

`src/tools.zig:76-87`（registry comptime 静态表）

| 工具 | deferred | 描述 |
|---|---|---|
| Read | ❌ | 读取文件 |
| Write | ❌ | 写入文件 |
| Edit | ❌ | 精确字符串替换 |
| ApplyPatch | ❌ | 应用 patch |
| Glob | ❌ | 文件模式匹配 |
| Grep | ❌ | ripgrep 搜索 |
| CodeMap | ❌ | 代码符号地图 |
| Bash | ❌ | 命令执行（AST 安全分析） |
| Task | ❌ | 任务管理（Create/Get/List/Update/Stop） |
| Agent | ❌ | spawn subagent |
| Skill | ❌ | 调用 skill |
| AskUserQuestion | ❌ | 用户问答 |
| EnterPlanMode | ❌ | 进入计划模式 |
| ExitPlanMode | ❌ | 退出计划模式 |
| WebSearch | ✅ | 网络搜索 |
| WebFetch | ✅ | 网页抓取 |
| KgRecall | ✅ | 图记忆检索 |
| KgRemember | ✅ | 图记忆存储 |

### tool_result 结构

```zig
.{ .tool_result = .{
    .tool_use_id = tool_use_id,
    .content = content,          // 结果文本
    .is_error = is_error,
} }
```

### 序列化格式

```json
{
    "name": "Read",
    "description": "Read a file from the local filesystem.",
    "input_schema": {
        "type": "object",
        "properties": {
            "file_path": { "type": "string", "description": "..." },
            "offset": { "type": "integer", "description": "..." },
            "limit": { "type": "integer", "description": "..." }
        },
        "required": ["file_path"]
    }
}
```

---

## 9. 对 alfred 的直接经验映射

| alfred 设计 | metacodes 经验 | 映射 |
|---|---|---|
| §7.3 四层熔断 | ZeroGainTracker hash 去误杀 + best-effort OOM | `fuse.rs` 直接参照 hash 算法 |
| §10.6 五级 compact | 阈值公式 + 9 段摘要 prompt + 5% 最小收益 + preview-then-commit | `compact.rs` 完整复用 |
| §19.1 suspend/resume | suspend.json schema + completed_results stash | `session.rs` 直接参照 |
| §6.17.6 model_switch_compact | 旧模型 compact + 仅大→小触发 | `model.rs` 复用 |
| §6.13 UI 协议 | PermissionChoice 4 选项 + fail-safe deny | `ui.rs` 参照 |
| §8 Prompt | section 列表 + cache_control 位置 + boundary 哨兵 | `prompt.rs` 参照 |
| §6.2 Tool | InputSchema + ToolEntry + deferred 标记 | `tool.rs` 参照 |
| §6.7 Sandbox | fail-safe 默认拒 + always_allow 持久化 | `permission.rs` 参照 |