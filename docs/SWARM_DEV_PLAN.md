# alfred Swarm 开发计划

> **策略**：用依赖拓扑驱动并行波次，每波内多 agent 并行编码，波次间做集成验收。模拟人类团队分工——先设计对齐、再并行编码、最后联调测试。
> **原则**：每个 agent 工作量可控（1-2 个文件/模块）；复杂 crate 先拆子任务再并行；每波结束做集成验收门。

---

## 1. 依赖拓扑分析

### 1.1 依赖图（从 ARCHITECTURE.md §4.2 提取）

```
proto ──→ config ──→ core ──→ permission ──→ sandbox
              │         │      ──→ memory
              │         │      ──→ perception
              │         │      ──→ verification
              │         │
              │         └──→ infra ──→ tools ──→ extensions ──→ swarm
              │                                    │
              │                                    ↓
              └──────────────────────→ server ──→ cli ──→ sdk
```

### 1.2 并行波次划分

关键洞察：`proto` 是万物之基，必须先完成。`core` 依赖 `proto+config` 但不依赖任何实现 crate——core 内部可按模块拆分并行。`permission/sandbox/memory/perception/verification` 五个实现 crate 只依赖 `core`，彼此无依赖——天然并行波次。

```
Wave 0: proto（全队基础，必须先完成）
  ↓
Wave 1: config + core 模块拆分并行（config 独立，core 内部 5 个 agent 并行）
  ↓
Wave 2: permission + sandbox + memory + perception + verification（5 路并行）
  ↓
Wave 3: infra（内部拆分 3 个 agent 并行：provider/session/net）
  ↓
Wave 4: tools（内部按工具组并行：io-tools / exec-tools / meta-tools）
  ↓
Wave 5: extensions + swarm（2 路并行）
  ↓
Wave 6: server + cli（2 路并行）
  ↓
Wave 7: sdk + 集成验收
```

---

## 2. 波次详细规划

### Wave 0: `alfred-proto`（全队基础）

**目标**：全部共享类型定义，serde+bincode roundtrip，零 impl 块。
**并行度**：1 agent（顺序依赖强，不宜拆分）。
**工时**：~2 小时。

| Agent | 模块 | 输入 | 交付标准 |
|---|---|---|---|
| A0 | 全部 14 个模块文件 | TECHNICAL_DESIGN §3.1 + ARCHITECTURE §6 | `cargo build` + serde roundtrip + 无 impl 块 |

**任务拆分**（A0 内部顺序）：
1. `Cargo.toml` + `lib.rs`
2. 简单类型：`usage.rs` / `stream.rs` / `error.rs` / `session.rs`
3. 核心类型：`message.rs` / `tool.rs` / `event.rs`
4. 协议类型：`permission.rs` / `ui.rs` / `model.rs`
5. 领域类型：`task.rs` / `memory.rs` / `verification.rs`
6. 测试：roundtrip + bincode + all variants

**验收门**：`cargo test -p alfred-proto` 全绿 → 解锁 Wave 1。

---

### Wave 1: `alfred-config` + `alfred-core` 模块拆分

**目标**：config 引擎 + core 全部 trait 定义 + AgentLoop + ModelRouter + PromptRegistry。
**并行度**：6 agents（config 独立 1 个 + core 内部 5 个并行）。
**工时**：~4-6 小时。

#### 依赖分析

core 内部模块分两类：
- **独立 trait 定义**（不互相依赖）：provider/tool/session/permission/sandbox/memory/perception/verification/hook/compactor/ui/mcp/fs/shell/exec_env → 可并行
- **编排层**（依赖 trait 定义）：agent_loop/model/prompt/injection/fuse/capability → 需等 trait 完成

因此 core 内部再分两子波次：

**Wave 1a（并行）**：

| Agent | 模块 | 依赖 | 交付标准 |
|---|---|---|---|
| A1 | `alfred-config` 全量 | proto | 6 层合并测试 + ENV_REGISTRY + 迁移 + 热重载 |
| A2 | core: `provider.rs` + `tool.rs` + `fs.rs` + `shell.rs` + `exec_env.rs` | proto | trait 定义 + ProviderRegistry + ToolRegistry |
| A3 | core: `session.rs` + `permission.rs` + `sandbox.rs` + `ui.rs` | proto | trait + Session/Conversation/Message + UiRequest/UiResponse |
| A4 | core: `memory.rs` + `perception.rs` + `verification.rs` + `mcp.rs` + `hook.rs` + `compactor.rs` | proto | trait 定义 + 数据结构 |
| A5 | core: `model.rs`（ModelCatalog + ModelRouter + ThinkingSpec） | proto | §6.17 全量 + clamp 算法 + resolve |

**Wave 1b（依赖 1a 完成）**：

| Agent | 模块 | 依赖 | 交付标准 |
|---|---|---|---|
| A6 | core: `agent_loop.rs` + `injection.rs` + `fuse.rs` | A2-A5 的 trait | 7 continue 状态机 + 4 层熔断 + mock loop 测试 |
| A7 | core: `prompt.rs` + `capability.rs` + `error.rs` + `lib.rs` | A2-A5 | PromptRegistry + Capabilities + re-export |

**验收门**：
- `cargo test -p alfred-config` 全绿
- `cargo test -p alfred-core` 全绿（含 mock provider 单轮 loop）
- `cargo tree -p alfred-core | grep infra` → 无输出（铁律）
- → 解锁 Wave 2

---

### Wave 2: 五个实现 crate 并行

**目标**：permission/sandbox/memory/perception/verification 全部实现。
**并行度**：5 agents。
**工时**：~3-4 小时。

| Agent | Crate | 依赖 | 交付标准 | 参照 |
|---|---|---|---|---|
| B1 | `alfred-permission` | core, proto | deny-first + always_allow + protected paths + 规则优先级 | metacodes-extract §6 |
| B2 | `alfred-sandbox` | core, proto, tree-sitter | path 穿越 + dangerousPatterns AST + 域名匹配 | metacodes-extract §6 |
| B3 | `alfred-memory` | core, proto, rusqlite | KG schema + kg_scoped_recall + compact 投影 + 任务锚 | metacodes-extract §4 |
| B4 | `alfred-perception` | core, proto, tree-sitter, lsp-types | 符号查询 + DepGraph + LSP Warming | — |
| B5 | `alfred-verification` | core, proto | 确定性检查 + judge veto + VerificationAgent | claude-code-extract §4 |

**并行性保证**：五个 crate 之间零依赖（仅共享 core），完全独立。

**验收门**：每个 crate `cargo test` 全绿 → 解锁 Wave 3。

---

### Wave 3: `alfred-infra`（内部拆分 3 路并行）

**目标**：provider client + session store + NetClient/NetScheduler。
**并行度**：3 agents。
**工时**：~3-4 小时。

| Agent | 模块 | 依赖 | 交付标准 | 参照 |
|---|---|---|---|---|
| C1 | `AnthropicProvider` + SSE 解析 | core, config, proto, reqwest | mock SSE → StreamChunk + credential per-call | claude-code-extract §7 |
| C2 | `SqliteSessionStore` + `FileSessionStore` | core, proto, rusqlite | save/load roundtrip + bincode 持久化 | metacodes-extract §2 |
| C3 | `NetClient`（H3→H2→H1 降级）+ `NetScheduler`（限流防风暴） | core, proto, quinn, h3, tower, governor, tower_governor | H3 降级测试 + 并发限制 + RPS 限流 + 熔断器 | ARCHITECTURE §3.8 |

**验收门**：`cargo test -p alfred-infra` 全绿 → 解锁 Wave 4。

---

### Wave 4: `alfred-tools`（内部按工具组并行）

**目标**：全部内置工具实现。
**并行度**：3 agents。
**工时**：~3-4 小时。

| Agent | 工具组 | 依赖 | 交付标准 |
|---|---|---|---|
| D1 | IO 工具：Read / Write / Edit / Glob / Grep | core, permission, sandbox, infra | 每工具集成测试 + 权限交互 + 大结果落盘 |
| D2 | 执行工具：Bash / Agent / Task* / Skill | core, permission, sandbox, infra, memory | Bash AST 安全 + subagent spawn + 任务管理 |
| D3 | 元工具：PlanGate / MemoryStore / Verify / WebSearch / WebFetch / AskUserQuestion | core, permission, infra, memory, verification | 计划生命周期 + KG 交互 + 验收 + 网络 + UI |

**验收门**：`cargo test -p alfred-tools` 全绿 → 解锁 Wave 5。

---

### Wave 5: `alfred-extensions` + `alfred-swarm`（2 路并行）

**并行度**：2 agents。
**工时**：~3-4 小时。

| Agent | Crate | 交付标准 |
|---|---|---|
| E1 | `alfred-extensions` | 插件加载 + import-cc + 热加载/卸载 |
| E2 | `alfred-swarm` | GoalCommander/Officer/Soldier + SharedBattlefield + lease 续期 |

**验收门**：两 crate `cargo test` 全绿 → 解锁 Wave 6。

---

### Wave 6: `alfred-server` + `alfred-cli`（2 路并行）

**并行度**：2 agents。
**工时**：~4-5 小时。

| Agent | Crate | 交付标准 |
|---|---|---|
| F1 | `alfred-server` | HTTP/SSE + ServerUiSink + 多租户 + 集成测试 |
| F2 | `alfred-cli` | clap + headless + TUI + slash command + E2E |

**验收门**：两 crate `cargo test` 全绿 → 解锁 Wave 7。

---

### Wave 7: `alfred-sdk` + 全局集成验收

**并行度**：2 agents。
**工时**：~2-3 小时。

| Agent | 任务 | 交付标准 |
|---|---|---|
| G1 | `alfred-sdk` | facade re-export + AlfredBuilder + 嵌入示例编译 |
| G2 | 全局集成验收 | `cargo test --workspace` + E2E + `cargo clippy -D warnings` + 铁律验证 |

**最终验收门**：
- `cargo build --workspace` 成功
- `cargo test --workspace` 全绿
- `cargo clippy --workspace -- -D warnings` 无警告
- `cargo tree -p alfred-core | grep infra` → 无输出
- E2E: `alfred -p "读取 src/main.rs 并报告行数"` → Done

---

## 3. 复杂度评估与拆分规则

### 3.1 何时拆分

一个 agent 任务满足以下任一条件时拆分：
- **文件数 > 5**：拆为多 agent
- **需要 > 200 行实现代码**：拆分
- **涉及跨模块逻辑编排**：单独 agent，先设计再编码
- **需要外部参照（extract 文件）**：在 prompt 中明确引用路径

### 3.2 复杂 crate 拆分方案

| Crate | 原始复杂度 | 拆分方案 |
|---|---|---|
| `alfred-proto` | 14 模块但全纯类型 | 不拆，1 agent 顺序产出 |
| `alfred-core` | 22 模块 + 状态机 | 拆 1a（5 agent trait 定义）+ 1b（2 agent 编排层） |
| `alfred-infra` | provider + session + net 三块独立 | 拆 3 agent |
| `alfred-tools` | 16+ 工具 | 拆 3 agent 按工具组 |
| `alfred-server` | HTTP + SSE + 多租户 | 不拆（单一 agent，参照 §3.11） |
| `alfred-cli` | headless + TUI + slash | 不拆（单一 agent，参照 §3.12） |

### 3.3 每个 Agent 的 prompt 模板

```
你是 alfred 项目的编码 agent，负责实现 {crate_name} 的 {module_list}。

## 设计参照
- 架构设计：docs/ARCHITECTURE.md §{section}
- 技术设计：docs/TECHNICAL_DESIGN.md §{section}
- 实现经验：docs/reference-extract/{extract_file} §{section}

## 依赖
- 已完成：{dependency_crates}（可直接 import）
- 你负责的文件：{file_list}

## 交付标准
{acceptance_criteria}

## 约束
- 遵循 ARCHITECTURE.md §4.2 依赖铁律
- 不修改其他 agent 负责的文件
- 不添加 copyright/license header
- 不添加 inline comments（除非请求）
- 风格与现有代码一致

## 完成后
1. `cargo build -p {crate_name}` 成功
2. `cargo test -p {crate_name}` 全绿
3. `cargo clippy -p {crate_name} -- -D warnings` 无警告
```

---

## 4. 波次间验收协议

### 4.1 验收门检查清单

每波结束时，由 orchestrator（主 agent）执行：

```bash
# 1. 编译检查
cargo build -p {wave_crates}

# 2. 测试检查
cargo test -p {wave_crates}

# 3. lint 检查
cargo clippy -p {wave_crates} -- -D warnings

# 4. 铁律检查（Wave 1b 起）
cargo tree -p alfred-core | grep -q "alfred-infra" && exit 1 || exit 0

# 5. 格式检查
cargo fmt --check -p {wave_crates}
```

### 4.2 集成对齐

每波验收后，orchestrator 检查：
- trait 签名是否与 ARCHITECTURE.md 一致
- 类型是否与 proto 定义匹配
- 是否有遗漏的模块/功能
- 下一波 agent 的依赖是否就绪

### 4.3 失败处理

- 单个 agent 失败：重试该 agent（不阻塞同波其他 agent）
- 验收门失败：orchestrator 诊断问题 → 分配修复 agent → 重新验收
- 跨 crate 不兼容：orchestrator 对齐 → 修复 → 重新验收

---

## 5. 总览：7 波次 × 25 agent 任务

| 波次 | 并行度 | 工时 | 累计 | Agent 数 |
|---|---|---|---|---|
| Wave 0: proto | 1 | 2h | 2h | 1 |
| Wave 1a: config + core traits | 5 | 3h | 5h | 5 |
| Wave 1b: core 编排层 | 2 | 2h | 7h | 2 |
| Wave 2: 5 个实现 crate | 5 | 4h | 11h | 5 |
| Wave 3: infra（3 路拆分） | 3 | 4h | 15h | 3 |
| Wave 4: tools（3 路拆分） | 3 | 4h | 19h | 3 |
| Wave 5: extensions + swarm | 2 | 4h | 23h | 2 |
| Wave 6: server + cli | 2 | 5h | 28h | 2 |
| Wave 7: sdk + 集成验收 | 2 | 3h | 31h | 2 |
| **总计** | **最大 5** | **~31h** | | **25** |

### 关键路径

```
proto(2h) → core 1a(3h) → core 1b(2h) → infra(4h) → tools(4h) → server(5h) → 集成(3h)
= 23h 关键路径
```

非关键路径（可并行）：permission/sandbox/memory/perception/verification(4h) 与 infra 并行；extensions/swarm(4h) 与 tools 并行。

---

## 6. 启动条件检查

开始 Wave 0 前需确认：

- [x] `docs/ARCHITECTURE.md` — 24 章完整
- [x] `docs/TECHNICAL_DESIGN.md` — §3.1-§3.12 + §4 + §5 完整
- [x] `docs/archive/MVP_SPEC.md` — vertical slice 定义（已归档，简化项表仍可参考）
- [x] `docs/presets/default_config.toml` — 配置默认值
- [x] `docs/presets/default_catalog.toml` — model 注册表
- [x] `docs/presets/prompts/` — 5 个 section 文本
- [x] `docs/reference-extract/` — 3 份提取 + 索引
- [x] workspace 骨架（Cargo.toml + 15 crate 目录）— `cargo build --workspace` 验证通过（2026-07-26）
- [x] pre-implementation spikes — 3 项全部验证通过，详见 `docs/SPIKE_RESULTS.md`

**全部就绪，可启动 Wave 0。**

### Spike 验证结论（2026-07-26）

1. **async trait**：core trait 必须用 `#[async_trait]` 宏（`trait_variant` 不支持 dyn dispatch）
2. **网络依赖**：`governor` 0.10（非 `governator`）+ `h3` 0.0.8 + `h3-quinn` 0.0.10（非 0.0.6/0.0.7）
3. **workspace 骨架**：15 crate 编译通过，依赖拓扑正确

---

## 7. Orchestrator 职责

orchestrator（主 agent / 用户）负责：

1. **启动每波**：创建 workspace 骨架 → 分配 agent 任务 → 启动并行
2. **监控进度**：等待 agent 完成 → 收集结果
3. **验收门**：每波结束执行 §4.1 检查清单
4. **集成对齐**：检查跨 crate 一致性 → 修复不兼容
5. **启动下一波**：确认依赖就绪 → 分配下一波任务

orchestrator **不编码**，只做协调和验收。编码全部由 subagent 完成。