# alfred MVP 实施规格

> **定位**：定义第一个可运行 agent 的 vertical slice，验证架构可行性，2-3 周交付。
> **原则**：最小可用 → 尽早验证 → 增量扩展。不做"大而全"的首次交付。

---

## 1. MVP 范围

### 1.1 Vertical Slice 构成

```
alfred-proto    （全量）    共享类型
alfred-config   （全量）    配置引擎
alfred-core     （全量）    trait + AgentLoop + PromptRegistry + ModelRouter
alfred-permission（全量）   权限引擎
alfred-infra    （子集）    仅 AnthropicProvider + SqliteSessionStore + reqwest HTTP client
                            不含：h3/quinn NetClient、MCP、OAuth、其他 provider
alfred-tools    （子集）    仅 Read / Edit / Bash / Grep / Glob
                            不含：Agent / Task / PlanGate / MemoryStore / Verify / WebSearch 等
alfred-cli      （子集）    仅 headless 模式（-p prompt）
                            不含：TUI / ratatui / slash command / interactive mode
```

### 1.2 MVP 能力

MVP agent 能完成以下完整循环：

```
用户 headless 提交 prompt
  → agent 读文件（Read/Grep/Glob）
  → 分析问题
  → 修改代码（Edit）
  → 运行测试（Bash: cargo test / npm test）
  → 根据 test 结果继续修改或 yield Done
  → 输出结果到 stdout
```

### 1.3 MVP 验收标准

| 验收项 | 具体标准 |
|---|---|
| **编译** | `cargo build -p alfred-cli` 成功（仅 MVP crate） |
| **单测** | 每个 crate 的单元测试全部通过 |
| **集成测试** | mock provider + mock tool 单轮 loop Done（TECHNICAL_DESIGN §5.2 alfred-core 测试） |
| **E2E 测试** | cassette 回放：headless `-p "读取 src/main.rs 并报告行数"` → Done |
| **真实 E2E** | 真实 Anthropic API：headless `-p "修复 src/parser.rs 中的编译错误"` → Done |
| **铁律验证** | `cargo tree -p alfred-core` 无 infra 依赖 |
| **无 panic** | E2E 测试中 agent loop 不 panic（tool 错误走 ToolError 不崩溃） |

### 1.4 MVP 不做清单

**明确排除**（后续 Phase 增量加入）：

| 排除项 | 原因 | 后续 Phase |
|---|---|---|
| sandbox crate | MVP 用 permission 规则兜底，无 AST 沙箱 | Phase 5 |
| memory crate | MVP 无 KG/记忆/蒸馏 | Phase 6 |
| perception crate | MVP 无 LSP/AST/DepGraph | Phase 7 |
| verification crate | MVP 无验收门，agent end_turn 即 Done | Phase 8 |
| MCP | MVP 无外部工具 server | Phase 9 完整 |
| h3/quinn NetClient | MVP 用 reqwest 即可 | Phase 9 完整 |
| OpenAI/Gemini provider | MVP 仅 Anthropic | Phase 9 完整 |
| OAuth | MVP 用 API key | Phase 9 完整 |
| tools: Agent/Task/PlanGate | MVP 无 subagent/计划/任务 DAG | Phase 10 完整 |
| tools: MemoryStore/Verify | MVP 无记忆/验收 | Phase 10 完整 |
| tools: WebSearch/WebFetch | MVP 无网络工具 | Phase 10 完整 |
| extensions crate | MVP 无插件包 | Phase 11 |
| swarm crate | MVP 无军团编排 | Phase 12 |
| server crate | MVP 无 HTTP server | Phase 13 |
| TUI / interactive mode | MVP 仅 headless | Phase 14 完整 |
| sdk crate | MVP 无 facade re-export | Phase 15 |
| model_switch_compact | MVP 无运行中切 model | Phase 3 完整 |
| complexity_routing | MVP 仅 default_model + fallback | Phase 3 完整 |
| UI 交互面板 | MVP 仅 headless，permission 走 config 规则 | Phase 14 |
| continue/resume | MVP 无中断恢复 | Phase 14 |
| Steer/Interrupt/FollowUp | MVP 无追加需求注入 | Phase 14 |

### 1.5 MVP 简化项

MVP 对部分功能做简化实现（不违反架构，但减少复杂度）：

| 功能 | MVP 简化 | 完整版（后续） |
|---|---|---|
| Compact | 仅 microCompact + compactWithSummary（2 级） | 五级降级 |
| 熔断 | ZeroGain + SameToolError + MaxIterations（3 层） | 四层（+CostBudget） |
| Prompt | 静态前缀 + ENV + TOOLS（3 section） | 全 section registry |
| Permission | config 规则 + always_allow + deny-first | + UiSink 交互面板 |
| ModelRouter | default_model + fallback_model | + task_routing + complexity_routing |
| Session | SqliteSessionStore，无 suspend/resume | + suspend.json + resume |
| Error recovery | 重试 + fallback model（2 策略） | 全分类降级 |
| ToolRegistry | 静态注册（无 tool_updates） | + 动态注册 + deferred |

---

## 2. 依赖前置物

MVP 编码前需产出以下文件（可并行，各 1-2 天）：

### 2.1 `crates/alfred-config/defaults/default_config.toml`

所有配置项的编译期默认值。MVP 需要的字段：

```toml
model = "claude-sonnet-4-20250514"
provider = "anthropic"

[budget]
max_iterations = 50
max_tokens_per_turn = 16384

[compact]
auto_threshold_offset = 13000
block_threshold_offset = 3000
max_tool_result_bytes = 8192

[permissions]
# MVP: headless 模式 deny-first，关键路径预配置 allow
```

### 2.2 `crates/alfred-core/catalog/default_catalog.toml`

ModelRouter 依赖的 model 注册表。MVP 仅需 Anthropic 3 个 model：

```toml
[[models]]
id = "claude-sonnet-4-20250514"
provider = "anthropic"
display_name = "Claude Sonnet 4"
tier = "Standard"
context_window = 200000
max_output_tokens = 16384
aliases = ["sonnet", "claude-sonnet"]

[models.pricing]
input_per_mtok = 3.0
output_per_mtok = 15.0
cache_write_per_mtok = 3.75
cache_read_per_mtok = 0.30

[models.caps]
supports_vision = true
supports_tool_use = true
supports_cache_control = true
supports_parallel_tool_use = true
supports_thinking = true

[models.thinking]
format = "AnthropicReasoningEffort"
default_level = "medium"

[models.thinking.level_map]
off = null
minimal = "low"
low = "low"
medium = "medium"
high = "high"
xhigh = null
max = null
```

### 2.3 `crates/alfred-core/prompts/`

MVP 仅需 3 个 section 的实际文本：

```
prompts/
├── intro.md          # "You are alfred, a high-performance Rust Agent SDK..."
├── role.md           # "Your role is to help with software engineering tasks..."
├── actions.md        # "You have access to tools: Read, Edit, Bash, Grep, Glob..."
└── output_efficiency.md  # "Be concise, direct, minimize output tokens..."
```

文本内容可从 `claude-code-extract.md §5` 改编。

### 2.4 `tests/cassettes/`

MVP E2E 测试的 cassette 录制：

```
tests/cassettes/
├── simple_qa.json          # 简单问答（无工具）
├── read_file.json          # Read 工具单轮
└── edit_and_test.json      # Edit + Bash cargo test 多轮
```

---

## 3. 交付节奏

### 3.1 MVP 内部 Phase（2-3 周）

| 子 Phase | Crate | 工时估算 | 依赖 | 交付标志 |
|---|---|---|---|---|
| M1 | `alfred-proto` | 2 天 | 无 | serde roundtrip 测试通过 |
| M2 | `alfred-config` | 2 天 | M1 | 6 层合并测试 + default_config.toml |
| M3 | `alfred-core` | 5 天 | M1, M2 | mock provider 单轮 loop Done + 铁律验证 |
| M4 | `alfred-permission` | 2 天 | M3 | deny-first 测试 + always_allow |
| M5 | `alfred-infra`（子集） | 3 天 | M3 | AnthropicProvider SSE 解析 + SqliteSessionStore |
| M6 | `alfred-tools`（子集） | 2 天 | M4, M5 | Read/Edit/Bash/Grep/Glob 集成测试 |
| M7 | `alfred-cli`（headless） | 2 天 | M6 | `alfred -p "..."` E2E 通过 |

```
M1 ─→ M2 ─→ M3 ─→ M4 ─→ M5 ─→ M6 ─→ M7
              ↑
         前置物并行产出（catalog/config/prompts/cassette）
```

### 3.2 MVP 交付后的扩展路径

MVP 验证架构后，按 ARCHITECTURE.md §23 路线增量扩展：

```
MVP Done
  → Phase 5 (sandbox) → Phase 6 (memory) → Phase 7 (perception)
  → Phase 8 (verification) → Phase 9 完整 (infra)
  → Phase 10 完整 (tools) → Phase 11 (extensions)
  → Phase 12 (swarm) → Phase 13 (server) → Phase 14 完整 (cli TUI)
  → Phase 15 (sdk)
```

每 Phase 独立可测，不破坏 MVP 已有功能。

---

## 4. MVP 架构约束

MVP 必须遵守的架构铁律（不可简化）：

1. **`alfred-core` 零 IO 依赖**——CI `cargo tree` 验证
2. **trait 定义在 core，实现在下层**——不可为图快把实现塞进 core
3. **AgentLoop 是状态机**——7 continue 点结构保留（即使部分 continue 点为 no-op）
4. **Done 是状态转换**——MVP 无 verification 时 `end_turn + no tool_use` 即 Done，但状态机结构保留 verification gate（continue 2 为 no-op）
5. **Projection compact 不删原始**——boundary 推进，消息保留
6. **Permission deny-first**——规则匹配 deny 优先
7. **ProviderRequest 携带 credential**——即使 MVP 单租户也要走 credential 路径

---

## 5. MVP 测试策略

### 5.1 测试分层

| 层级 | 范围 | MVP 覆盖 |
|---|---|---|
| 单元测试 | 每个 crate 的 struct/fn | ✅ 全覆盖 |
| 集成测试 | mock provider + real loop | ✅ alfred-core |
| E2E cassette | 回放测试 | ✅ 3 个 cassette |
| E2E 真实 API | 真实 Anthropic | ✅ 1 个冒烟测试 |

### 5.2 MVP 必须通过的测试

```rust
// 1. proto: serde roundtrip
test_message_serde_roundtrip
test_message_bincode_roundtrip
test_agent_event_all_variants

// 2. config: 6 层合并
test_6_layer_merge_priority
test_sensitive_field_trusted_only
test_env_registry_completeness

// 3. core: 单轮 loop
test_single_turn_loop_mock
test_tool_use_continuation
test_zero_gain_tracker
test_same_tool_error_tracker
test_max_iterations
test_no_infra_dependency  // 铁律

// 4. permission: deny-first
test_deny_first_semantics
test_always_allow_persisted

// 5. infra: provider SSE
test_anthropic_sse_parse
test_sqlite_session_persist

// 6. tools: 每工具
test_read_tool
test_bash_tool_permission
test_edit_tool

// 7. E2E: headless
test_headless_single_prompt     // cassette
test_headless_read_file         // cassette
test_headless_edit_and_test     // cassette
```

---

## 6. MVP 风险与缓解

| 风险 | 概率 | 影响 | 缓解 |
|---|---|---|---|
| Anthropic SSE 解析复杂度 | 中 | 高 | 参照 claude-code-extract §7 + metacodes request.zig |
| Edition 2024 async fn in trait Send 约束 | 中 | 高 | 预留 trait_variant 方案，必要时退回 async-trait 宏 |
| reqwest SSE 流式在 Windows 的兼容性 | 低 | 中 | MVP 用 reqwest（非 h3），Windows 测试覆盖 |
| compact 阈值在 mock 模型下失效 | 低 | 低 | 32K MIN_EFFECTIVE 下限（metacodes-extract §4） |
| prompt 文本质量影响 agent 行为 | 中 | 中 | 从 claude-code-extract §5 改编，逐步调优 |

---

*本规格定义 alfred 第一个可交付物。MVP Done 后按 §3.2 扩展路径增量推进至完整版。*