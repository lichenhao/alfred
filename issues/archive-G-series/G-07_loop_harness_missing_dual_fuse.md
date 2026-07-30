# G-07: Loop Harness 缺少双熔断器 — ZeroGain + SameToolError

> 优先级：P1（loop harness 核心机制缺失）
> 创建日期：2026-07-29
> 关联：参考 metacodes §1 ZeroGainTracker + SameToolErrorTracker

## 问题

AgentLoop 有 4 个 fuse（continue_point/iteration/budget/token），但缺少 metacodes 中验证过的两个关键熔断器：

1. **ZeroGainTracker**：检测"成功但零信息增益的重复"——同 (tool,input) 产出相同 result 多次
2. **SameToolErrorTracker**：检测"同工具同错误连续 N 轮"——agent 陷入错误循环

当前 agent 可能陷入"反复读同一文件"或"反复尝试同一失败命令"的死循环，消耗大量 token 而无进展。

## 证据

`crates/alfred-core/src/agent_loop.rs` 的 fuse 检查（`check_fuses` 方法）：
- `ContinuePointFuse` — 7 continue point 计数
- `IterationFuse` — max_iterations
- `BudgetFuse` — USD budget
- `TokenFuse` — max_tokens_per_turn

**缺少**：
- 无 `ZeroGainTracker` — 不会检测"同输入同输出"的打转
- 无 `SameToolErrorTracker` — 不会检测"同工具同错误"的循环

## 与参考产品对照

### metacodes 双熔断正交设计

**ZeroGainTracker** (`agent_loop.zig:91-114`)：
```zig
pub const ZeroGainTracker = struct {
    const Entry = struct { result_hash: u64, count: u32 };
    map: std.AutoHashMap(u64, Entry),  // key = sig_hash(tool_name + input)

    pub fn record(self, sig_hash, result_hash) u32 {
        // result 变了 → 重置计数（有信息增益）
        // result 相同 → count++，达到 MAX_ZERO_GAIN_REPEAT(3) → 熔断
    }
};
```

**SameToolErrorTracker** (`agent_loop.zig:126-140`)：
```zig
pub const SameToolErrorTracker = struct {
    last_tool: ?[]const u8 = null,
    last_error: ?[]const u8 = null,
    count: u32 = 0,
    // 同工具同错连续 MAX_SAME_TOOL_ERROR(3) 次 → 熔断
};
```

**关键设计**：
- `result_hash` 变了就重置——避免误杀"同输入但结果不同"（有信息增益）
- `record` 用 `catch return 0`——best-effort OOM 不阻塞主循环
- `reset` 在成功完成后调用——清除记录

### claude-code

有 `StreamingToolExecutor` 的错误级联策略：只级联 Bash 错误，不级联 Read/WebFetch 错误——避免独立工具误杀。但没有显式的 zero-gain 检测。

## 影响

- **token 浪费**：agent 反复读同一文件/跑同一命令，消耗大量 token 无进展
- **用户等待**：agent 陷入死循环，用户看到不断重复的工具调用
- **budget 熔断器触发太晚**：只有 USD 耗尽才停止，而非检测到无进展就停止

## 修复方案

1. 新增 `ZeroGainTracker`：
   - `sig_hash = hash(tool_name + input_json)`
   - `result_hash = hash(tool_result_content)`
   - `record(sig_hash, result_hash)` → 返回当前重复计数
   - `reset(sig_hash)` → 成功完成后清除
   - 阈值 `MAX_ZERO_GAIN_REPEAT = 3`
2. 新增 `SameToolErrorTracker`：
   - 记录 `last_tool`/`last_error`/`count`
   - 同工具同错连续 3 次 → 熔断
   - 不同工具或不同错误 → 重置
   - 阈值 `MAX_SAME_TOOL_ERROR = 3`
3. 在 `check_fuses` 中加入两个新 fuse：
   - `ZeroGainFuse` — zero_gain_tracker 计数 ≥ 3
   - `SameToolErrorFuse` — same_tool_error_tracker 计数 ≥ 3
4. tool dispatch 后调用 `record`，成功完成调用 `reset`

## 验收

- agent 连续 3 次调用 `Read("same.txt")` 得到相同内容 → 第 3 次后熔断
- agent 连续 3 次调用 `Bash("npm test")` 得到相同错误 → 第 3 次后熔断
- agent 调用 `Read("a.txt")` 和 `Read("b.txt")` 不会触发熔断（不同输入）
- agent 调用 `Read("a.txt")` 得到不同内容（文件被修改）不会触发熔断（不同输出）
- 白盒测试覆盖两个 tracker 的 record/reset/count 逻辑