# G-04: WebSearch/WebFetch/AskUser/PlanGate 四个工具假实现

> 优先级：P1（伪装成功的假实现）
> 创建日期：2026-07-29
> 关联：P-08（Task 工具 placeholder）

## 问题

`alfred-tools/src/meta.rs` 中 4 个工具声称已实现，但实际返回硬编码字符串伪装成功，未执行任何真实操作。这比 `todo!()` 更危险——因为返回 `Ok` 而非 `Err`，LLM 和用户会误认为操作已成功完成。

## 证据

### WebSearchTool (L302-315)
```rust
async fn call(&self, ctx: &ToolContext, input: ToolInput) -> Result<ToolResult, ToolError> {
    // ...
    Ok(ToolResult::text(format!("web search queued for: {}", query)))
    // ↑ 未执行搜索，返回"已排队"字符串冒充成功
}
```

### WebFetchTool (L366-383)
```rust
Ok(ToolResult::text(format!("web fetch queued: {}", url)))
// ↑ 未抓取任何网页，返回"已排队"字符串
```

### AskUserTool (L434-459)
```rust
Ok(ToolResult::text(format!("question sent to user: {}", question)))
// ↑ 未通过 ui_sink 发送给用户，返回"已发送"字符串
```

### PlanGateTool (L51-78)
```rust
Ok(ToolResult::text("plan mode entered"))
// ↑ 未切换 SessionMode，返回"已进入计划模式"字符串
```

## 与参考产品对照

- **claude-code**：
  - WebSearch/WebFetch 有真实 HTTP 请求实现
  - AskUserQuestion 有完整 schema（header/question/options/multiSelect）+ permission dialog
  - ExitPlanModeV2 有 `checkPermissions` + teammate 模式 mailbox 通信
- **metacodes**：WebSearch/WebFetch 为 deferred 工具，有真实网络请求
- **pi**：ExtensionUIContext 有完整 RPC JSONL 协议 + `createDialogPromise` 实现 AskUser

## 影响

- **LLM 被欺骗**：LLM 收到"web search queued for: ..."会认为搜索已提交，基于不存在的搜索结果继续推理
- **用户被欺骗**：AskUser 返回"question sent to user"但用户从未收到问题
- **Plan 模式失效**：PlanGate 返回"plan mode entered"但 SessionMode 未切换，后续行为不一致
- **黑盒测试误判**：测试看到 `Ok` 返回会误认为工具正常工作

## 修复方案

1. **WebSearch**：接入 `alfred-infra` 的 `NetClient`，执行真实搜索 API 调用
2. **WebFetch**：接入 `NetClient`，执行 HTTP GET + 内容提取
3. **AskUser**：通过 `caps.ui_sink.interact()` 发送问题，等待用户响应
4. **PlanGate**：通过 `caps.session.set_mode(SessionMode::Planning)` 切换模式
5. 若某工具暂不可用，必须返回 `Err(ToolError::NotImplemented)` 而非 `Ok(假字符串)`

## 验收

- WebSearch 返回真实搜索结果（含标题、URL、摘要）
- WebFetch 返回网页内容（或 HTTP 错误）
- AskUser 通过 ui_sink 发送问题并返回用户选择
- PlanGate 切换 `SessionMode` 后，后续 tool dispatch 受 plan mode 约束
- `rg "queued for|queued:|sent to user|mode entered" crates/` 零匹配