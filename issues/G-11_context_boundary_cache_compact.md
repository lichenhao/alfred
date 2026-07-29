# G-11: 上下文管理缺少 boundary cache + 5 级 compact 策略

> 优先级：P1（上下文管理核心能力不足）
> 创建日期：2026-07-29
> 关联：参考 claude-code §2/§3；metacodes §4

## 问题

当前 `SimpleCompactor` 是最简单的截断式压缩——直接丢弃旧消息。缺少 claude-code 和 metacodes 验证过的：

1. **Boundary cache 策略**：system prompt 静态/动态分区 + `cache_control: ephemeral` 标记
2. **5 级 compact 降级**：从轻度摘要到全量重写，而非直接截断
3. **model_switch_compact**：旧模型 compact 后切换到新模型
4. **preview-then-commit**：compact 前预览，compact 后验证

## 证据

### SimpleCompactor 仅截断

`crates/alfred-core/src/capability.rs` — `SimpleCompactor`：
- `should_compact` — 基于 token 阈值
- `compact` — 截断旧消息，保留最近 N 条
- 无摘要生成
- 无分级策略
- 无 LLM 调用

### 无 boundary cache

`crates/alfred-core/src/prompt.rs` — system prompt 构建无 `cache_control` 标记：
- 静态前缀和动态部分无分区
- 无 `__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__` 哨兵
- 无 ephemeral cache 标记

### 无 5 级降级

| 级别 | claude-code/metacodes | alfred |
|------|----------------------|--------|
| L1: 轻度摘要 | 摘要最近 N 轮 | ❌ |
| L2: 中度摘要 | 摘要更多轮 + 保留 anchors | ❌ |
| L3: 重度摘要 | 全量摘要 + 保留关键信息 | ❌ |
| L4: 全量重写 | 重新构建 system prompt | ❌ |
| L5: 熔断 | 停止 + 提示用户 | ❌ |

## 与参考产品对照

### claude-code

**Boundary cache** (`services/claude.ts:buildSystemPromptBlocks`)：
- 静态前缀（INTRO~OUTPUT_EFFICIENCY）→ `cache_control: ephemeral`
- 动态部分（ENV/PROJECT_CONTEXT/MEMORY）→ 不缓存
- 哨兵 `__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__` 分割

**5 级 compact** (`compaction.ts`)：
- 阈值公式：`context_window - auto_threshold_offset`
- 20K token 预留
- `NO_TOOLS_PREAMBLE` — compact 期间禁用工具
- 熔断器 — compact 失败 N 次后停止

### metacodes

**5 级降级** (`agent_loop.zig`)：
- 阈值公式 + 9 段摘要 prompt
- 5% 最小收益检查 — compact 后如果收益 < 5% 则升级到下一级
- `preview-then-commit` — compact 前预览效果，compact 后验证收益
- `model_switch_compact` — 旧模型 compact + 仅大→小触发

## 影响

- **上下文窗口浪费**：无 cache_control，每次请求重新处理完整 system prompt
- **对话历史丢失**：SimpleCompactor 直接截断，重要上下文被丢弃
- **无渐进式压缩**：要么不 compact，要么暴力截断，无中间策略
- **API 成本高**：无 cache hit，每次请求全量计费

## 修复方案

1. **Boundary cache**：
   - system prompt 分为静态前缀（cache_control: ephemeral）和动态部分
   - 使用 `__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__` 哨兵分割
   - Anthropic provider 支持 `cache_control` 字段
2. **5 级 compact**：
   - L1: 摘要最近 N 轮（保留 tool results）
   - L2: 摘要更多轮 + 保留 task anchors
   - L3: 全量摘要 + 保留关键决策
   - L4: 重新构建 system prompt
   - L5: 熔断 + 提示用户
3. **compact 收益检查**：compact 后 token 减少 < 5% 则升级到下一级
4. **NO_TOOLS_PREAMBLE**：compact 期间禁用工具调用
5. **model_switch_compact**：compact 后切换到更小/更便宜的模型

## 验收

- system prompt 静态部分有 `cache_control: ephemeral` 标记
- compact 后 token 减少至少 5%，否则升级级别
- compact 期间不执行工具调用
- 5 级 compact 各级有对应的白盒测试
- 黑盒测试：长对话后 agent 仍能引用早期关键信息