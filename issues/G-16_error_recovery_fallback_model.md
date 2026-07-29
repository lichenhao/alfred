# G-16: 错误恢复缺少 fallback model + streaming 降级

> 优先级：P2（韧性不足）
> 创建日期：2026-07-29
> 关联：参考 claude-code §7；metacodes §3

## 问题

AgentLoop 的错误恢复机制不完整，缺少 claude-code 和 metacodes 验证过的：

1. **Fallback model**：529（overloaded）连续 N 次后自动切换到备用模型
2. **Streaming→non-streaming 降级**：streaming 失败时降级为 non-streaming
3. **Retry-After 优先**：429 响应的 `Retry-After` header 优先于指数退避
4. **stop_reason 分流**：`aborted`/`length`/`error` 不同 stop_reason 不同处理

## 证据

`crates/alfred-core/src/agent_loop.rs` + `error.rs` — 当前错误处理：
- 有基础重试（base=500ms, cap=32s, 25% jitter）
- 无 fallback model 逻辑
- 无 streaming→non-streaming 降级
- 无 `Retry-After` header 解析
- 无 `stop_reason` 分流

## 与参考产品对照

### claude-code

**Fallback model** (`query.ts`)：
- 529（overloaded）连续 3 次 → 切换到 fallback model
- fallback model 通常是更小/更可用的模型

**Streaming→non-streaming**：
- streaming 失败 → 降级为 non-streaming 请求

**Retry-After 优先**：
- 429 响应有 `Retry-After` header → 优先使用该值而非指数退避

### metacodes

**model_switch_compact** (`agent_loop.zig`)：
- 旧模型 compact + 仅大→小触发
- compact 后切换到更小模型

**stop_reason 分流**：
- `aborted` — 用户主动中止，不重试
- `length` — token 超限，触发 compact
- `error` — 服务端错误，重试

### pi

**ErrorClass** (`agent-loop.ts`)：
- `handleRunFailure` 分类错误：aborted/length/error/rate_limit/overloaded
- 每类错误有不同的恢复策略

## 影响

- **529 时无降级**：服务端过载时 agent 直接失败，而非切换到备用模型
- **streaming 失败无降级**：streaming 中断时 agent 直接失败，而非降级为 non-streaming
- **429 退避不精确**：不读 `Retry-After` header，可能过早重试
- **stop_reason 处理粗糙**：`length` 不触发 compact，`aborted` 不必要重试

## 修复方案

1. **Fallback model**：
   - `ModelCatalog` 配置 fallback 链（如 `claude-sonnet-4 → claude-haiku → gpt-4o`）
   - 529 连续 3 次 → 切换到 fallback model
   - 切换后记录 warning 事件
2. **Streaming→non-streaming**：
   - streaming 请求失败 → 降级为 non-streaming
   - 降级后仍失败才返回错误
3. **Retry-After 优先**：
   - 429 响应解析 `Retry-After` header
   - 有该 header → 等待指定秒数
   - 无该 header → 使用指数退避
4. **stop_reason 分流**：
   - `aborted` → 不重试，返回 `AgentError::Aborted`
   - `length` → 触发 compact 后重试
   - `error` → 指数退避重试
   - `rate_limit` → Retry-After 退避

## 验收

- 529 连续 3 次后自动切换到 fallback model
- streaming 失败后降级为 non-streaming 并成功完成
- 429 响应有 `Retry-After: 5` 时等待 5 秒后重试
- `stop_reason: length` 触发 compact 后重试成功
- `stop_reason: aborted` 不重试，直接返回
- 白盒测试覆盖每种 stop_reason 的处理路径