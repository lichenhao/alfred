# alfred — 高性能 Rust Agent SDK · 最终架构设计（评审版）

> **定位**：服务化 server 优先 + 可嵌入 SDK 双形态；Rust trait + feature 实现；声明式插件包 + MCP 扩展；tokio 异步运行时。
> **能力对齐** `cc-t2z/metacodes`，分层借鉴 `claude-code-main`，极简可扩展借鉴 `pi`，行为设计借鉴 SWE-agent ACI + 前沿 harness engineering 研究。
>
> **设计哲学**：Done 是证据授权的状态转换非 agent 自报；Loop 是状态机不是循环；Agent 有过去（图记忆）和未来（任务 DAG）；感知全貌而非管中窥豹；沙箱统一且多平台；军团分层且协议完整；config 单一入口无死代码；prompt 是动态组装的缓存友好产物；错误是分类的降级路径不是崩溃。

---

## 目录

1. [术语定义](#1-术语定义)
2. [可观测对比矩阵](#2-可观测对比矩阵)
3. [alfred 取长补短总策略](#3-alfred-取长补短总策略)
4. [Cargo Workspace 与依赖铁律](#4-cargo-workspace-与依赖铁律)
5. [统一配置引擎](#5-统一配置引擎config)
6. [核心引擎层 trait 体系](#6-核心引擎层-trait-体系)
7. [Agent Loop 状态机](#7-agent-loop-状态机)
8. [Prompt 工程与动态组装](#8-prompt-工程与动态组装)
9. [Plan 模式全生命周期](#9-plan-模式全生命周期)
10. [记忆系统与知识蒸馏](#10-记忆系统与知识蒸馏)
11. [Token 预算与上下文窗口](#11-token-预算与上下文窗口)
12. [错误恢复与弹性容错](#12-错误恢复与弹性容错)
13. [沙箱安全引擎](#13-沙箱安全引擎)
14. [感知系统（五感）](#14-感知系统五感)
15. [完成判定引擎](#15-完成判定引擎)
16. [MCP 协议与外部集成](#16-mcp-协议与外部集成)
17. [可观测性与遥测](#17-可观测性与遥测)
18. [军团编排与一步到底交付](#18-军团编排与一步到底交付)
19. [会话恢复与追加需求](#19-会话恢复与追加需求)
20. [对象生命周期与内存策略](#20-对象生命周期与内存策略)
21. [服务化部署形态](#21-服务化部署形态)
22. [声明式插件包规范](#22-声明式插件包规范)
23. [落地实施路线](#23-落地实施路线)
24. [附录：前沿研究引用](#24-附录前沿研究引用)

---

## 1. 术语定义

消除二义性的基础。所有章节使用以下术语的精确含义。

### Run / Turn / IO-Gap

| 术语 | 定义 | 边界 | 对应代码概念 |
|---|---|---|---|
| **Run** | 一次完整的 agent 执行，从用户提交 prompt 到 agent yield `Done` | `AgentLoop::run()` 的整个生命周期 | 一个 `AgentStream` |
| **Turn** | Run 内的一次 LLM call + 其触发的 tool/subagent 执行 | 从 `build_request` 到 `parse_stop` | loop 的一次迭代 |
| **IO-Gap** | 两个 Turn 之间的间隙：上一轮 tool/subagent 完成 → 下次 LLM call 前 | inter-turn gap | `[continue 1]` drain steer_queue |
| **In-Stream** | LLM 正在 streaming token 的时段 | provider.stream 返回到 stream end | Interrupt 注入点 |
| **Post-Run** | agent yield `Done` 之后 | Done 到真正 END | FollowUp 注入点 |

### 其他关键术语

| 术语 | 定义 |
|---|---|
| **Session** | 一个对话上下文，持有 Conversation + 配置 + 状态，可跨多个 Run |
| **Conversation** | Session 内的消息序列（Message 数组），支持投影式 compact |
| **Capabilities** | 注入给 Tool/Subagent 的能力包（Arc<dyn Trait> 集合），可裁剪 |
| **AcceptanceSpec** | 完成判定标准（确定性硬门 + 可选 LLM judge） |
| **TaskDAG** | Plan 审批后落 KG 的任务依赖图，frontier 注入 loop |
| **KG** | 知识图谱（sqlite + hnswlib），存储实体-关系 + 任务 DAG + 项目索引 |
| **Boundary** | 投影式 compact 的游标，标记已压缩与未压缩的分界（原始消息不删） |
| **TaskAnchor** | compact 时标记的不可压缩消息（in_progress 任务相关） |

---

## 2. 可观测对比矩阵

四项目在 16 个维度的逐项对比。每项给出具体实现特征而非仅星级，便于评估。

### 2.1 Loop 与完成判定

| 维度 | metacodes | claude-code | pi | **alfred** |
|---|---|---|---|---|
| 续轮判定 | 直接用 stop_reason 分支 | **不信任 stop_reason**，用 `needsFollowUp`（检查 tool_use blocks） | tool result 含 terminate / queue 耗尽 | 不信任 stop_reason，用 `has_pending_tool_use` 确定性续轮 |
| 防发散熔断 | 三层：同错3次 + ZeroGainTracker + max_turns | 状态机防螺旋 + budget + maxTurns | **无** | 四层：同错 + 零增益 + 成本 + 迭代上限 |
| max_tokens 恢复 | 注入"Continue"，限3次 | 两阶段：先 collapse drain 再 reactive compact | length stop → 拒绝截断的 tool calls | 注入续写 + 限次 + 超限则 compact |
| 完成判定 | goal 模式存在但 loop 不读 goal | VERIFICATION_AGENT 对抗验证（只读子agent） | **无** | 确定性证据门 + bounded judge + VerificationAgent |
| stop hook | 仅 side-effect，不 gate | 可 block | **无** | `StopOutcome: Allow/Block/ForceContinue` 可 gate |

### 2.2 配置与 Prompt

| 维度 | metacodes | claude-code | pi | **alfred** |
|---|---|---|---|---|
| 配置来源 | 6层（含死代码 FileConfig） | 5层+policy+plugin，但 Settings/GlobalConfig 双体系 | 2层，applyOverrides 死代码 | 6层显式优先级表，单一 ConfigEngine，无死代码（review 移除 global 层） |
| Schema 校验 | ✗ | Zod + JSON Schema + schemastore | ✗（`JSON.parse as Settings`） | serde 声明式 + 编译期生成 JSON Schema |
| 迁移 | ✗ | 版本化 11 迁移函数 | 幂等无版本 | 版本化迁移链 |
| env 管理 | 分散3处 | 分散各模块 | 分散各模块 | 统一 ENV_REGISTRY 注册表 |
| prompt 组装 | 单字符串 concat + 静态段 | **boundary 哨兵 + section registry + per-block cacheScope** | 单字符串 concat | boundary 哨兵 + section registry + cacheScope |
| prompt 缓存 | 顶层单 cache_control | **per-block cacheScope（global/session/null）** | 三断点但无 section 管理 | per-block cacheScope + section registry 清理 |
| 体积控制 | deferred 预留 | **ToolSearch deferred loading（省~11K token）** | snippet 化 | ToolSearch + deferred + 大结果落盘 |

### 2.3 记忆与上下文

| 维度 | metacodes | claude-code | pi | **alfred** |
|---|---|---|---|---|
| 记忆通道 | AutoMem(memdir) + KG(tinykg) | memdir(markdown) + SessionMemory | **无** | 三通道：CLAUDE.md + AutoMem + KG |
| 图记忆 | ✅ tinykg 实体-关系图 + BM25 | ✗ | ✗ | ✅ KG 实体-关系 + hnswlib 向量 + BM25 |
| compact 策略 | **纯投影**（boundary 推进，原始不删）+ 任务锚 | 替换式（丢旧）+ 五级降级 | CompactionEntry append-only | 纯投影 + 任务锚 + 五级降级 |
| compact 触发 | pre-sampling 每 turn，三级（auto/warn/block） | pre-sampling 每 turn + reactive | **纯手动** | pre-sampling 每 turn，三级渐进 + 五级降级 |
| 自动蒸馏 | ✗（Stop hook 可挂脚本） | ✅ extractMemories（每轮）+ autoDream（跨session）+ SessionMemory | ✗ | MemoryExtractor（每轮）+ MemoryConsolidator（跨session）+ SkillCrystallizer |
| 跨 compact 预算 | cost 跨 run 累计 | taskBudgetRemaining 跨 compact 减扣 | ✗ | cost 闸门 + taskBudgetRemaining |
| 会话恢复 | **suspend.json + resumeRun 跨进程** | sessionRestore（无挂起） | SessionTree 重建 | suspend/resume 跨进程 + SessionTree |
| 追加需求 | ✗ | interrupt（中断 stream） | **三队列 steer/followUp/nextTurn** | 三模式 Steer+Interrupt+FollowUp + steer_propagation |

### 2.4 安全与感知

| 维度 | metacodes | claude-code | pi | **alfred** |
|---|---|---|---|---|
| 文件沙箱 | realpath + denyWrite 优先 | denyWrite settings | ✗（trait 可换但默认无限制） | realpath + denyWrite + protected paths |
| 命令沙箱 | unescape 修复 | **tree-sitter AST 分析** | ✗ | tree-sitter AST + dangerousPatterns + unescape |
| 网络沙箱 | **配置未落地**（死代码） | allowedDomains | ✗ | allowedDomains/deniedDomains 落地 |
| 平台覆盖 | 仅 macOS Seatbelt | 多平台 | ✗ | macOS Seatbelt + Linux bubblewrap + Windows AppContainer |
| LSP 感知 | ✅（冷启动误报） | ✅ | ✗ | ✅ + LSP Warming 防误报 |
| AST 感知 | ✗（砍了 tree-sitter） | 仅 Bash AST | ✗ | tree-sitter 多语言 AST |
| 依赖图/调用图 | ✗ | ✗ | ✗ | 持久化 DepGraph + CallGraph |
| MCP transport | stdio only | stdio/SSE/HTTP/WS | ✗（拒绝 MCP） | 全 transport |
| MCP OAuth | ✗ | ✅ PKCE 全栈 | ✗ | ✅ PKCE 全栈 |
| MCP deferred | ✗ | ✅ ToolSearch | ✗ | ✅ ToolSearch |

### 2.5 编排与可观测

| 维度 | metacodes | claude-code | pi | **alfred** |
|---|---|---|---|---|
| Plan 载体 | XML+md，**落 KG DAG** | md 文件 | 助手文本 | XML+md，落 KG DAG |
| Plan 依赖图 | ✅ fan-out/join + auto-unlock | ✗ | ✗ | ✅ fan-out/join + auto-unlock |
| 子 agent | worktree 隔离 | fork+继承上下文 | spawn 扩展 | AgentLoop 复用 + Capabilities 裁剪 |
| 多 agent 协作 | swarm+teammate（协议不全） | coordinator+teammate+remote | supervisor | 分层 GoalCommander→Officer→Soldier→Verification |
| 权限跨 agent | deny 兜底 | permissionSync+bridge | ✗ | leaderPermissionBridge + lease 续期 |
| 日志 | 4级+模块过滤+RequestId | 5级+pattern+buffered/immediate | /debug 手动 dump | tracing + 模块过滤 + RequestId |
| Tracing | span 平衡契约（诚实标注缺口） | OTel 全栈+Perfetto | 设计文档未实现 | span 平衡契约 + NDJSON 导出 |
| 录制回放 | --record cassette | VCR fixture | ✗ | --record cassette |
| 诊断 | context_pressure 4级 + ZeroGainTracker + last_error | diagnosticTracking + tokenBudget + heap dump | cache-stats | context_pressure + ZeroGain + last_error + cache miss |

---

## 3. alfred 取长补短总策略

| 维度 | 借鉴来源 | alfred 做法 | 解决的痛点 |
|---|---|---|---|
| Loop | metacodes 熔断 + cc 状态机 | 四层熔断 + 7-continue 状态机 + 不信任 stop_reason + 完成判定门 | pi 无防发散、metacodes 无状态机 |
| 完成判定 | cc VERIFICATION_AGENT + Cortex Loop | 确定性证据门 + bounded LLM judge + VerificationAgent | 三项目均依赖 LLM 自判 |
| Config | cc schema+migration + pi 中心化 | 单一 ConfigEngine + 声明式 schema + 显式优先级表 + 统一 env 注册表 | 三项目均有死代码/双体系/分散 |
| Plan | metacodes KG DAG + cc 多 agent | PlanGate：XML+md → 审批 → KG DAG → frontier → auto-unlock | metacodes 无多 agent、cc 无 DAG |
| 记忆 | metacodes 投影+任务锚 + cc 蒸馏 | 三通道 + 投影 compact（原始不丢）+ 任务锚 + 自动蒸馏 | metacodes 无蒸馏、cc 无任务锚 |
| 追加需求 | pi steer + cc interrupt + pi followUp | 三模式：Steer(inter-turn 不中断)+Interrupt(in-stream 中断)+FollowUp(post-run) | metacodes 无追加、cc 无排队 |
| Skill 蒸馏 | cc skillify+skillImprovement + ASI/AutoSkills | SkillCrystallizer + SkillImprover | metacodes/pi 无蒸馏 |
| Prompt | cc boundary+registry+ToolSearch | boundary 哨兵 + section registry + deferred loading + cache scope | metacodes 缓存粒度粗、pi 无缓存 |
| 错误恢复 | cc 7 continue+fallback + metacodes 熔断 | 分类降级 + fallback model + streaming→non-streaming + withhold | pi 无 fallback、metacodes 无 streaming 降级 |
| Token | metacodes USD 闸门 + cc taskBudget | USD 闸门 + taskBudgetRemaining 跨 compact + 五级 compact | pi 无自动 compact |
| 沙箱 | cc 三层+AST + metacodes fail-safe | 统一引擎：文件+命令(AST)+网络(落地)+平台 | metacodes 网络未落地、pi 无沙箱 |
| 感知 | cc Bash AST + metacodes LSP + pi addedToolNames | 五感 + 持久化 DepGraph/CallGraph + LSP Warming | pi 无嗅觉、metacodes 无 AST |
| MCP | cc 全 transport+OAuth+deferred | 全 transport + OAuth + deferred + 权限中继 | metacodes stdio only、pi 拒绝 |
| 军团 | cc coordinator + metacodes swarm + HALO | 分层 GoalCommander→Officer→Soldier→Verification + SharedBattlefield | metacodes 协议不全、pi 无内置 |

**六大设计原则**：
1. **Done 是证据授权的状态转换**，非 agent 自报。
2. **Loop 是状态机不是循环**：多分支 continue + 确定性续轮 + 四层熔断。
3. **Agent 有过去（图记忆）和未来（任务 DAG）**：KG recall + task frontier 注入，compact 任务锚保底。
4. **Config 单一入口无死代码**：声明式 schema + 显式优先级 + 统一 env 注册表。
5. **Prompt 是动态组装的缓存友好产物**：boundary 哨兵 + section registry + deferred loading。
6. **错误是分类的降级路径**：可重试/不可重试/需介入，fallback model + streaming 降级。

---

## 4. Cargo Workspace 与依赖铁律

### 4.1 Workspace 结构

```
alfred/
├── crates/
│   ├── alfred-proto/             # 共享协议类型（纯数据，零逻辑）
│   ├── alfred-config/            # 统一配置引擎
│   ├── alfred-core/              # 引擎层（trait + loop + 类型，零 IO 实现）
│   ├── alfred-permission/        # 权限引擎
│   ├── alfred-sandbox/           # 沙箱执行引擎
│   ├── alfred-memory/            # 记忆系统（三通道+KG+TaskDAG+蒸馏）
│   ├── alfred-perception/        # 感知系统（LSP/AST/依赖图）
│   ├── alfred-verification/      # 完成判定引擎
│   ├── alfred-infra/             # 基础设施（provider/fs/shell/session/auth/mcp/transport/NetClient/NetScheduler）
│   ├── alfred-tools/             # 内置工具（含 PlanGate/MemoryStore/Verify）
│   ├── alfred-extensions/        # 插件包加载器
│   ├── alfred-swarm/             # 军团编排
│   ├── alfred-server/            # 服务化 HTTP/gRPC server
│   ├── alfred-cli/               # CLI + TUI
│   └── alfred-sdk/               # 嵌入式 facade
├── plugins/                      # 官方插件包示例
└── docs/
```

### 4.2 依赖铁律（编译期保证）

| crate | 允许依赖 | 禁止依赖 |
|---|---|---|
| `alfred-proto` | serde, serde_json（可选 prost） | 任何 alfred crate |
| `alfred-config` | alfred-proto, notify, toml, serde | alfred-core 及以上 |
| `alfred-core` | alfred-proto, async-trait, serde, futures, tracing, tokio(仅 sync 原语), uuid, chrono, parking_lot | 任何 infra/sandbox/memory/perception/verification/tools/server/cli, rusqlite |
| `alfred-permission` | alfred-core, alfred-proto | alfred-sandbox 及以上 |
| `alfred-sandbox` | alfred-core, alfred-proto, tree-sitter | alfred-permission 及以上 |
| `alfred-memory` | alfred-core, alfred-proto, rusqlite, hnswlib | alfred-perception 及以上 |
| `alfred-perception` | alfred-core, alfred-proto, tree-sitter, lsp-types | alfred-verification 及以上 |
| `alfred-verification` | alfred-core, alfred-proto | alfred-infra 及以上 |
| `alfred-infra` | alfred-core, alfred-config, alfred-proto, reqwest, quinn, h3, h3-quinn, hyper, tower, governor, tokio, dashmap | alfred-tools 及以上 |
| `alfred-tools` | alfred-core + alfred-permission + alfred-sandbox + alfred-memory + alfred-perception + alfred-verification + alfred-infra | alfred-extensions 及以上 |
| `alfred-extensions` | alfred-core, alfred-tools, alfred-proto | alfred-swarm 及以上 |
| `alfred-swarm` | alfred-core, alfred-tools, alfred-memory, alfred-verification | alfred-server/cli/sdk |
| `alfred-server` | 全部下层 | — |
| `alfred-cli` | 全部下层 | — |
| `alfred-sdk` | 全部下层（re-export） | — |

**隔离证明**：`alfred-core` 可被独立 `cargo build` + `cargo test`，不依赖任何 IO 实现。

### 4.3 各 crate 职能边界与验收标准

| crate | 职能（做什么） | 不做什么 | 验收边界（交付标准） |
|---|---|---|---|
| `alfred-proto` | 定义全部共享数据类型（Message/Event/Tool/Permission/Session/Usage/Error/Task/Memory） | 任何逻辑 | `cargo build` + serde roundtrip 测试 + 无 `impl` 块（纯类型） |
| `alfred-config` | 配置加载/合并/迁移/热重载/消费 | 业务逻辑 | 6层合并优先级测试 + 迁移测试 + 热重载测试 + ENV_REGISTRY 完整性测试 |
| `alfred-core` | 定义全部 trait + AgentLoop 状态机 + PromptRegistry + ModelCatalog/ModelRouter + UiRequest/UiResponse 协议 + 类型编排 | 任何 IO 实现 | mock provider/tool 单轮 loop 测试 + `Cargo.toml` 无 infra 依赖 + trait 全覆盖测试 + model 路由测试 + UI 面板协议测试 |
| `alfred-permission` | PermissionEngine 实现 + 规则匹配 + fail-safe | 沙箱执行 | deny-first 测试 + protected paths 测试 + 规则优先级测试 |
| `alfred-sandbox` | 文件/命令/网络/平台沙箱 | 权限决策（由 permission crate 做） | path 穿越测试 + dangerousPatterns AST 测试 + 网络域名匹配测试 |
| `alfred-memory` | 三通道记忆 + KG + TaskDAG + 蒸馏 | LSP/AST 感知 | recall 相关性门测试 + compact 投影测试（原始不删）+ 任务锚测试 + 蒸馏 forked agent mock 测试 |
| `alfred-perception` | LSP/AST/DepGraph/CallGraph + 项目索引 | 记忆存储 | 符号查询测试 + 增量更新测试 + LSP Warming 状态测试 |
| `alfred-verification` | 确定性检查 + VerificationAgent + judge | 工具实现 | test/build/lint gate mock 测试 + judge veto 测试（deterministic 有 veto） |
| `alfred-infra` | provider client + fs/shell impl + session store + auth + mcp client + transport + NetClient(HTTP/3) + NetScheduler | trait 定义（在 core） | mock SSE provider 测试 + MCP stdio 连接测试 + session sqlite 持久化测试 + HTTP/3 降级测试 + 网络调度限流测试 |
| `alfred-tools` | 内置 Tool 实现（Read/Write/Edit/Bash/Grep/Glob/Agent/Task/PlanGate/MemoryStore/Verify 等） | trait 定义（在 core） | 每个工具集成测试 + 权限交互测试 + 大结果落盘测试 |
| `alfred-extensions` | 插件包 manifest 解析 + 声明式 tool/command/skill/mcp/check 加载 | 工具执行（委托 tools crate） | 插件加载测试 + import-cc 转换测试 + 热加载/卸载测试 |
| `alfred-swarm` | GoalCommander/Officer/Soldier/Verification 编排 + SharedBattlefield | 单 agent loop（在 core） | 多 agent 编排测试 + 权限同步测试 + lease 续期测试 |
| `alfred-server` | HTTP/SSE/WS + 多租户 + quota + SessionManager | 业务逻辑 | 集成测试（创建会话→发消息→SSE→权限回执）+ 多租户隔离测试 + load test |
| `alfred-cli` | clap 参数 + ratatui TUI + headless + MCP server 模式 | 引擎逻辑 | E2E 测试（headless -p 模式 + TUI 交互） |
| `alfred-sdk` | facade re-export + AlfredBuilder + quickstart | 新逻辑 | 嵌入示例编译 + builder 链式构造测试 |

---

## 5. 统一配置引擎（Config）

### 5.1 设计目标
杜绝混乱加载/消费/冲突/优先级策略。单一入口、声明式 schema、显式优先级表、统一 env 注册表、版本化迁移、热重载、无死代码。

### 5.2 配置来源与优先级表

> **设计决策（review 修订）**：移除 `global`（`/etc/alfred/`）层——几乎无实际场景需要系统级 agent 配置，徒增合并复杂度与可信来源歧义。alfred 是面向开发者的 SDK，配置边界只需 user / project / local 三层即可覆盖所有真实部署形态。多机器共享配置由环境变量或部署工具（Ansible/Nix）负责，不应由 SDK 自身承担。

| 优先级 | 来源 | 路径 | trusted | 说明 |
|---|---|---|---|---|
| 0 | defaults | 编译期 | ✅ | Rust struct 默认值 |
| 1 | user | `~/.alfred/config.toml` | ✅ | 用户级（跨项目共享偏好） |
| 2 | project | `.alfred/config.toml` | ❌ | 项目级（git 跟踪，团队共享） |
| 3 | local | `.alfred/config.local.toml` | ❌ | 项目本地（gitignore，个人覆盖） |
| 4 | env | `ALFRED_*` | ✅ | 环境变量（统一注册表，CI/容器首选） |
| 5 | cli | `--flag` | ✅ | CLI 参数（单次运行覆盖） |
| 6 | plugin | 插件 `plugin.toml [config]` | ❌ | 插件注入（仅插件自身命名空间） |

### 5.3 合并语义

- **普通字段**：高优先级覆盖低优先级（last-wins merge）。
- **安全敏感字段**（`api_key`/`permissions`/`sandbox`/`exec`）：只从 `trusted=true` 来源取，deny 优先（任一层 deny 即 deny）。
- **数组字段**（如 `permission_rules`）：按优先级拼接，高优先级在前。

### 5.4 ConfigEngine trait

```rust
pub trait ConfigEngine: Send + Sync {
    /// 获取配置值（唯一消费方式）
    fn get<T: DeserializeOwned>(&self, key: &str) -> Result<T, ConfigError>;
    fn get_or_default<T: DeserializeOwned + Default>(&self, key: &str) -> T;
    /// 监听配置变更（热重载）
    fn watch(&self, key: &str, cb: Arc<dyn Fn(ConfigValue) + Send + Sync>);
    /// 列出所有来源
    fn sources(&self) -> &[ConfigSource];
    /// 调试用：查看合并后全量
    fn raw_merged(&self) -> &serde_json::Value;
    /// 运行时写入（增量合并写盘）
    fn set(&self, key: &str, value: ConfigValue, scope: ConfigScope) -> Result<(), ConfigError>;
}

pub struct ConfigSource {
    pub name: String,
    pub priority: u32,
    pub path: Option<PathBuf>,
    pub trusted: bool,
}

pub enum ConfigScope { User, Project, Local }
```

### 5.5 声明式 Schema

```rust
#[derive(Deserialize, ConfigSchema)]
pub struct AlfredConfig {
    #[config(key = "model", default = "claude-sonnet-4")]
    pub model: String,
    #[config(key = "provider", default = "anthropic")]
    pub provider: String,
    #[config(key = "provider.api_key", sensitive = true)]
    pub api_key: Option<String>,
    #[config(key = "model_routing")]
    pub model_routing: RouterConfig,         // §6.17.4
    #[config(key = "permissions", sensitive = true, merge = "deny_first")]
    pub permissions: PermissionConfig,
    #[config(key = "sandbox", sensitive = true)]
    pub sandbox: SandboxConfig,
    #[config(key = "memory")]
    pub memory: MemoryConfig,
    #[config(key = "compact")]
    pub compact: CompactConfig,
    #[config(key = "budget")]
    pub budget: BudgetConfig,
    #[config(key = "prompt")]
    pub prompt: PromptConfig,
    #[config(key = "net")]
    pub net: NetSchedulerConfig,             // §3.8 NetScheduler
    #[config(key = "plugins")]
    pub plugins: PluginsConfig,
}

pub struct BudgetConfig {
    pub max_cost_usd: Option<f64>,
    pub max_iterations: u32,
    pub max_tokens_per_turn: u32,
    pub context_window: u32,
}

pub struct CompactConfig {
    pub auto_threshold_offset: u32,   // default 13000
    pub warn_threshold_offset: u32,   // default 20000
    pub block_threshold_offset: u32,  // default 3000
    pub max_tool_result_bytes: u32,   // default: window/8
}

pub struct MemoryConfig {
    pub kg_backend: KgBackend,        // Sqlite / SqliteWithVector
    pub autosync_to_kg: bool,         // default true
    pub consolidator_interval_hours: u32, // default 24
    pub consolidator_min_sessions: u32,   // default 5
}
```

### 5.6 统一 env 注册表

```rust
pub static ENV_REGISTRY: &[EnvBinding] = &[
    EnvBinding { var: "ALFRED_MODEL", key: "model", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_PROVIDER", key: "provider", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_API_KEY", key: "provider.api_key", priority: 4, sensitive: true },
    EnvBinding { var: "ALFRED_FALLBACK_MODEL", key: "model_routing.fallback_model", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_BUDGET_USD", key: "budget.max_cost_usd", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_NET_MAX_CONCURRENT", key: "net.max_concurrent", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_NET_MAX_RPS", key: "net.max_rps", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_LOG", key: "log.level", priority: 4, sensitive: false },
    EnvBinding { var: "ALFRED_PROMPT_OVERRIDE_INTRO", key: "prompt.override.intro", priority: 4, sensitive: false },
    // ... 所有 env 统一注册
];
```

### 5.7 版本化迁移

```rust
pub trait ConfigMigration {
    fn from_version(&self) -> u32;
    fn migrate(&self, raw: &mut serde_json::Value) -> Result<(), ConfigError>;
}
// config_version 字段记录版本，load 时按序跑迁移
```

### 5.8 热重载
- `notify` crate watch 所有配置文件。
- 变更 → 重新 merge → `watch` 回调通知消费者。
- `internal_writes` 标志防回环。

### 5.9 配置消费约束
- **唯一消费方式**：`ConfigEngine::get<T>(key)` 或注入 `Arc<dyn ConfigSource>`（core trait）。
- **禁止**任何模块直接读文件/env——lint 规则 `banned_direct_config_read` 约束。
- `ConfigSource` trait（core 层定义）：
```rust
pub trait ConfigSource: Send + Sync {
    fn get(&self, key: &str) -> Option<ConfigValue>;
    fn provider_kind(&self) -> ProviderKind;
    fn model(&self) -> &str;
    fn budget(&self) -> BudgetConfig;
}
```

---

## 6. 核心引擎层 trait 体系

`alfred-core` 定义全部核心 trait，零 IO 实现。

> **async trait 方案决策（spike 验证 2026-07-26）**：所有需要动态分发（`Arc<dyn Trait>`）的 core trait **必须用 `#[async_trait]` 宏**。`trait_variant::make(Send)` 生成的 trait 包含 `impl Trait` 返回类型，不是 dyn compatible，不能用于 `Capabilities` 中的 `Arc<dyn Provider>` 等场景。`trait_variant` 仅适用于静态分发的内部 trait。详见 `docs/SPIKE_RESULTS.md`。

### 6.1 Provider

```rust
#[async_trait]
pub trait Provider: Send + Sync {
    async fn stream(
        &self,
        req: &ProviderRequest,
        ctx: &ProviderCtx,
    ) -> Result<ProviderStream, ProviderError>;
    fn capabilities(&self) -> ProviderCaps;
    fn models(&self) -> &[ModelDesc];
}

pub type ProviderStream =
    Pin<Box<dyn Stream<Item = Result<StreamChunk, ProviderError>> + Send>>;

pub struct ProviderRequest {
    pub model: String,
    pub messages: Vec<ProviderMessage>,
    pub tools: Vec<ToolDefinition>,
    pub system_prompt: String,
    pub max_tokens: u32,
    pub temperature: Option<f32>,
    pub tool_choice: ToolChoice,
    pub cache_control: Vec<CacheBreakpoint>, // per-block cache 标记
    pub credential: Credential,              // per-call 凭证（多租户隔离）
    pub thinking: ThinkingParams,            // per-call 思考参数（见 §6.17.2）
}

/// 解析后的思考参数（由 ModelRouter 从抽象 ThinkingLevel + model ThinkingSpec 生成）
pub enum ThinkingParams {
    Disabled,
    Anthropic { effort: String },     // "low"/"medium"/"high"
    OpenAi { effort: String, summary: Option<String> },
    DeepSeek { budget: u32 },
    ChatTemplate { injection: String },
}

pub enum Credential {
    ApiKey(String),
    OAuth { token: String, refresh_token: Option<String> },
    None, // Provider 构造时已绑定凭证（单租户模式）
}

pub struct ProviderCtx {
    pub cancel: CancellationToken,
    pub usage_sink: Arc<dyn UsageSink>,  // trait 对象，可累积状态
    pub trace_span: Span,
}

/// Usage 累积器 trait（Fn 无法自然持有可变状态，改用 trait 对象）
pub trait UsageSink: Send + Sync {
    fn report(&self, usage: Usage);
}

pub struct ProviderCaps {
    pub supports_thinking: bool,
    pub supports_vision: bool,
    pub supports_cache_control: bool,
    pub supports_tool_choice: bool,
    pub max_context_tokens: u32,
    pub max_output_tokens: u32,
}

pub enum StreamChunk {
    TextDelta(String),
    ToolUseDelta { id: String, name: String, partial_json: String },
    ToolUseComplete { id: String, name: String, input: serde_json::Value },
    UsageUpdate(Usage),
    Stop(StopReason),
}

pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Stopped,
    Error(String),
}
```

- `ProviderRegistry` 持有 `HashMap<String, Arc<dyn Provider>>`，按 provider id 路由，插件包可注入。

**model → provider 路由规则**：

model 字符串（如 `claude-sonnet-4`）到 provider id 的映射由 `ModelCatalog`（§6.17.3）+ `ProviderRegistry::resolve(model)` 联合解析。规则：
1. `ModelCatalog::get(id_or_alias)` 先解析别名（`"sonnet"` → `"claude-sonnet-4-..."`），获取 `ModelDesc`。
2. `ProviderRegistry::resolve(model_id)` 遍历已注册 provider，找到 `models()` 含该 model id 的 provider。
3. 若多个 provider 服务同名 model，取注册顺序第一个（可被 config `model_provider_override` 覆盖）。
4. `fallback_model` 切换时，同样走 catalog + resolve——可能切到不同 provider。
5. `ModelRouter`（§6.17.4）负责按任务类别/复杂度选择 model + thinking_level。
6. 解析失败 → `ProviderError::ModelNotFound`。

### 6.2 Tool

```rust
#[async_trait]
pub trait Tool: Send + Sync {
    fn def(&self) -> &ToolDefinition;
    async fn call(
        &self,
        input: ToolInput,
        caps: &Capabilities,
    ) -> Result<ToolResult, ToolError>;
    async fn check_permission(
        &self,
        input: &ToolInput,
        caps: &Capabilities,
    ) -> PermissionDecision;
    fn is_read_only(&self) -> bool { false }
    fn is_concurrency_safe(&self) -> bool { false }
    fn perception_category(&self) -> PerceptionCategory { PerceptionCategory::Other }
    fn cache_scope(&self) -> CacheScope { CacheScope::Session }
}

pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value, // JSON Schema
}

pub struct ToolInput {
    pub tool_use_id: String,
    pub input: serde_json::Value,
}

pub struct ToolResult {
    pub tool_use_id: String,
    pub content: Vec<ContentBlock>,     // Text / Image / Json
    pub is_error: bool,
    pub tool_updates: Vec<ToolUpdate>,  // 动态注册/注销工具
    pub metadata: Option<ToolMetadata>, // usage / subagent_session_id / large_result_ref
}

pub enum ToolUpdate {
    Add { name: String, def: ToolDefinition, tool: Arc<dyn Tool> },
    Remove(String),
}

pub enum PerceptionCategory { Eye, Tactile, Olfactory, Ear, Extension, Other }
pub enum CacheScope { Global, Session, None }
```

- `ToolRegistry` 持有 `HashMap<String, Arc<dyn Tool>>`，支持运行时动态注册（`ToolResult.tool_updates` 触发，借鉴 pi `addedToolNames`）。

**tool_updates 并发安全模型**：
- 流式只读工具在 streaming 期间并发执行，其 `ToolResult.tool_updates` **不立即应用**到 registry。
- loop 将 turn 内所有 `tool_updates` 收集到 `pending_updates: Vec<ToolUpdate>`。
- **在 inter-turn gap（[continue 1]）统一应用**：`ToolRegistry::apply_updates(pending_updates)`——此时无并发工具执行，无竞态。
- `ToolRegistry` 内部用 `RwLock` 读锁供并发工具查询，写锁仅在 `apply_updates` 时短暂持有。
- `apply_updates` 前会检查：不注销当前 turn 正在调用的工具（延迟到下一 turn）。

### 6.3 Capabilities（能力包）

> **可选能力策略**：`memory`/`perception`/`verification`/`mcp` 在 MVP 或精简部署中可能不存在实现。策略是提供 **Noop 实现**（而非 `Option`），保持 `Capabilities` 字段类型不变，避免所有 trait 方法的 `Option` 解包污染调用方代码：
>
> ```rust
> pub struct NoopMemoryEngine;
> #[async_trait]
> impl MemoryEngine for NoopMemoryEngine {
>     async fn recall_auto(&self, _: &str, _: &RecallScope) -> Result<Vec<MemoryEntry>, MemoryError> { Ok(vec![]) }
>     async fn store_auto(&self, _: MemoryEntry) -> Result<MemoryId, MemoryError> { Ok(MemoryId::nil()) }
>     // ... 其他方法返回空/默认值
> }
> // 类似 NoopPerceptionEngine / NoopVerificationEngine / NoopMcpRegistry
> ```
>
> `Capabilities::minimal()` 构造函数用 Noop 填充可选能力，`Capabilities::full()` 用真实实现。

```rust
pub struct Capabilities {
    pub fs: Arc<dyn FileSystem>,
    pub shell: Arc<dyn Shell>,
    pub exec_env: Arc<dyn ExecutionEnv>,
    pub session: Arc<dyn SessionHandle>,
    pub permission: Arc<dyn PermissionEngine>,
    pub sandbox: Arc<dyn SandboxEngine>,
    pub memory: Arc<dyn MemoryEngine>,
    pub perception: Arc<dyn PerceptionEngine>,
    pub verification: Arc<dyn VerificationEngine>,
    pub mcp: Arc<dyn McpRegistry>,
    pub hooks: Arc<dyn HookRegistry>,
    pub config: Arc<dyn ConfigSource>,
    pub cancel: CancellationToken,
    pub event_sink: Arc<dyn EventSink>,
}
```

- `Capabilities` 是 `Clone`（`Arc` 内部共享），轻量传递。
- 子代理通过 `Capabilities::clone_for_subagent(spec: &SubagentSpec)` 裁剪：
  - `fs` 根目录收窄到 subagent 工作目录。
  - `shell` 可移除（只读 subagent）。
  - `session` 换新 SessionId。
  - `permission` rules 继承但可收严。
  - `cancel` 换新 token（父 cancel 时级联取消子）。

```rust
pub struct SubagentSpec {
    pub work_dir: Option<PathBuf>,     // None = 继承
    pub allow_shell: bool,
    pub tool_subset: Option<Vec<String>>, // None = 继承全部
    pub permission_mode: PermissionMode,  // Inherit / Strict / ReadOnly
    pub max_depth: u32,                   // 递归 spawn 深度
    pub model: Option<String>,            // None = 按 SubagentModelPolicy（§6.17.4），Some = 显式指定
    pub thinking_level: Option<ThinkingLevel>,  // None = 按 router/model 默认
}
```

### 6.4 Session / SessionStore

```rust
#[async_trait]
pub trait SessionStore: Send + Sync {
    async fn load(&self, id: &SessionId) -> Result<Session, SessionError>;
    async fn save(&self, sess: &Session) -> Result<(), SessionError>;
    async fn list(&self, filter: &SessionFilter) -> Result<Vec<SessionMeta>, SessionError>;
    async fn delete(&self, id: &SessionId) -> Result<(), SessionError>;
}

pub struct Session {
    pub id: SessionId,
    pub conversation: Conversation,
    pub config: SessionConfig,
    pub usage: Usage,
    pub permission_rules: Vec<PermissionRule>,
    pub active_tools: HashSet<String>,
    pub task_dag_id: Option<DagId>,
    pub goal_ref: Option<GoalSpec>,
    pub mode: SessionMode,               // Normal / Plan / Suspended
    pub injection: InjectionChannels,    // steer/interrupt/followUp/nextTurn
    pub boundary: usize,                 // compact 投影游标
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub struct SessionConfig {
    pub model: Option<String>,          // None = 由 ModelRouter 决定（§6.17.4），Some = 会话级默认
    pub fallback_model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,  // None = 由 router/model 决定
    pub max_iterations: u32,
    pub max_continuations: u32,
    pub cost_budget_usd: Option<f64>,
    pub acceptance_spec: Option<AcceptanceSpec>,
}

pub enum SessionMode { Normal, Plan { prev_mode: Box<SessionMode> }, Suspended(SuspendInfo) }

pub struct Conversation {
    pub messages: Vec<Message>,          // 全量消息（投影式 compact 不删）
    pub boundary: usize,                  // 已压缩到此处（0 = 未压缩）
    pub task_anchors: HashSet<usize>,     // 不可压缩的消息 index
}

impl Conversation {
    pub fn append(&mut self, msg: Message) -> usize; // 返回 index
    pub fn active_messages(&self) -> &[Message];     // 返回 boundary 之后的消息
    pub fn render_for_provider(&self) -> Vec<ProviderMessage>; // 内部读 self.boundary 做投影
    pub fn estimate_tokens(&self) -> u32;
    pub fn mark_task_anchor(&mut self, idx: usize);
}

pub struct Message {
    pub role: Role,                       // User / Assistant / System
    pub content: Vec<ContentBlock>,
    pub interrupted: bool,                // Interrupt 时标记
    pub metadata: Option<MessageMetadata>,
}

pub enum ContentBlock {
    Text(String),
    ToolUse { id: String, name: String, input: serde_json::Value },
    ToolResult { tool_use_id: String, content: Vec<ContentBlock>, is_error: bool },
    Image { media_type: String, data: Vec<u8> },
    Thinking(String),
}

pub enum Role { User, Assistant, System }
```

### 6.5 SessionHandle

```rust
#[async_trait]
pub trait SessionHandle: Send + Sync {
    fn id(&self) -> &SessionId;
    async fn append_message(&self, msg: Message) -> Result<usize, SessionError>;
    async fn active_messages(&self) -> Result<Vec<Message>, SessionError>;
    async fn estimate_tokens(&self) -> Result<u32, SessionError>;
    fn mode(&self) -> SessionMode;
    async fn set_mode(&self, mode: SessionMode);
    fn injection(&self) -> &InjectionChannels;
}
```

### 6.6 Permission

```rust
#[async_trait]
pub trait PermissionEngine: Send + Sync {
    async fn check(
        &self,
        req: &PermissionRequest,
        caps: &Capabilities,
    ) -> Result<PermissionDecision, PermissionError>;
    fn add_rule(&self, rule: PermissionRule);
    fn rules(&self) -> &[PermissionRule];
}

pub struct PermissionRequest {
    pub tool_name: String,
    pub scope: PermissionScope,
    pub target: String,           // 路径/命令/url
    pub input: serde_json::Value, // tool input 原始值
}

pub enum PermissionScope { Read, Write, Exec, Net, Mcp }

pub enum PermissionDecision { Allow, Deny { reason: String }, Ask }
// 当 check 返回 Ask 时，AgentLoop 通过 UiSink::interact(PermissionAsk(...))
// 弹出权限确认面板（§6.13.3），用户响应后转为 Allow/Deny。

pub struct PermissionRule {
    pub scope: PermissionScope,
    pub pattern: String,           // glob / 命令前缀 / 域名
    pub decision: PermissionDecision,
    pub source: String,            // 来源标记
}
```

### 6.7 Sandbox

```rust
#[async_trait]
pub trait SandboxEngine: Send + Sync {
    async fn validate_path(&self, path: &Path, mode: AccessMode) -> Result<(), SandboxError>;
    async fn validate_command(&self, cmd: &CommandSpec) -> Result<(), SandboxError>;
    async fn validate_network(&self, target: &str) -> Result<(), SandboxError>;
    fn platform_profile(&self) -> SandboxProfile;
}

pub enum AccessMode { Read, Write, Execute }
pub struct CommandSpec { pub program: String, pub args: Vec<String> }
pub enum SandboxProfile { Seatbelt, Bubblewrap, AppContainer, None }
```

### 6.8 Memory

```rust
#[async_trait]
pub trait MemoryEngine: Send + Sync {
    // 通道 A：项目记忆
    async fn load_project_memory(&self, cwd: &Path) -> Result<ProjectMemory, MemoryError>;
    // 通道 B：自管记忆
    async fn recall_auto(&self, query: &str, scope: &RecallScope) -> Result<Vec<MemoryEntry>, MemoryError>;
    async fn store_auto(&self, entry: MemoryEntry) -> Result<MemoryId, MemoryError>;
    // 通道 C：图记忆
    async fn kg_query(&self, q: &KgQuery) -> Result<KgResult, MemoryError>;
    async fn kg_upsert(&self, entity: MemoryEntity, relations: Vec<MemoryRelation>) -> Result<(), MemoryError>;
    async fn kg_scoped_recall(&self, query: &str, scope: &RecallScope) -> Result<Vec<ScoredEntity>, MemoryError>;
    // 任务 DAG
    async fn task_frontier(&self, dag_id: &DagId) -> Result<Vec<TaskNode>, MemoryError>;
    async fn task_update(&self, task_id: &TaskId, status: TaskStatus) -> Result<(), MemoryError>;
    async fn task_commit_dag(&self, plan: &ProposedPlan) -> Result<CommittedPlan, MemoryError>;
    // 文档化反向输出
    async fn export_docs(&self, scope: &ExportScope) -> Result<Vec<DocSection>, MemoryError>;
    async fn export_dag(&self, dag_id: &DagId) -> Result<String, MemoryError>; // GraphViz DOT
}

pub struct RecallScope {
    pub min_score: f32,        // 绝对地板
    pub decay_factor: f32,     // 相对衰减
    pub max_results: usize,
}

pub struct MemoryEntry {
    pub id: MemoryId,
    pub kind: MemoryKind,      // Decision / Pattern / Pitfall / ApiUsage / Note
    pub content: String,
    pub source_session: SessionId,
    pub confidence: f32,
    pub created_at: DateTime<Utc>,
}

pub struct MemoryEntity {
    pub id: String,
    pub kind: EntityKind,      // Concept / Decision / File / Api / Pattern / Pitfall / Task
    pub content: String,
    pub metadata: serde_json::Value,
}

pub struct MemoryRelation {
    pub from: String,
    pub to: String,
    pub kind: RelationKind,    // DependsOn / Calls / Implements / Contradicts / Supersedes / PartOf
}

pub struct ScoredEntity {
    pub entity: MemoryEntity,
    pub score: f32,
    pub matched_relations: Vec<MemoryRelation>,
}
```

### 6.9 Perception

```rust
#[async_trait]
pub trait PerceptionEngine: Send + Sync {
    async fn symbols(&self, path: &Path) -> Result<Vec<Symbol>, PerceptionError>;
    async fn definitions(&self, symbol: &str) -> Result<Vec<Location>, PerceptionError>;
    async fn references(&self, symbol: &str) -> Result<Vec<Location>, PerceptionError>;
    async fn diagnostics(&self, path: &Path) -> Result<Vec<Diagnostic>, PerceptionError>;
    async fn ast(&self, path: &Path) -> Result<AstTree, PerceptionError>;
    async fn dependency_graph(&self, cwd: &Path) -> Result<DepGraph, PerceptionError>;
    async fn call_graph(&self, cwd: &Path) -> Result<CallGraph, PerceptionError>;
    async fn project_structure(&self, cwd: &Path) -> Result<ProjectTree, PerceptionError>;
    fn lsp_status(&self) -> LspStatus;  // Warming / Ready / Unavailable
}
```

### 6.10 Verification

```rust
#[async_trait]
pub trait VerificationEngine: Send + Sync {
    async fn verify(
        &self,
        spec: &AcceptanceSpec,
        caps: &Capabilities,
    ) -> Result<VerificationResult, VerificationError>;
    fn register_check(&self, check: Box<dyn AcceptanceCheck>);
}

pub trait AcceptanceCheck: Send + Sync {
    fn name(&self) -> &str;
    async fn run(&self, caps: &Capabilities) -> Result<CheckResult, VerificationError>;
    fn is_deterministic(&self) -> bool; // true = veto 权
}

pub struct AcceptanceSpec {
    pub criteria: Vec<Criterion>,
    pub hard_gates: Vec<Box<dyn AcceptanceCheck>>,
    pub judge: Option<JudgeConfig>,
    pub verification_agent: bool,
}

pub enum VerificationResult {
    Pass { evidence: Vec<Evidence> },
    Fail { evidence: Vec<Evidence>, reason: String },
    Inconclusive,
}

pub struct Evidence {
    pub check_name: String,
    pub passed: bool,
    pub output: String,
    pub artifacts: Vec<ArtifactRef>,
}
```

### 6.11 Hook

```rust
#[async_trait]
pub trait Hook: Send + Sync {
    async fn before_tool_call(
        &self, call: &mut ToolCall, caps: &Capabilities,
    ) -> Result<HookOutcome, HookError>;
    async fn after_tool_call(
        &self, call: &ToolCall, result: &mut ToolResult, caps: &Capabilities,
    ) -> Result<HookOutcome, HookError>;
    async fn before_message(
        &self, msg: &mut Message, caps: &Capabilities,
    ) -> Result<HookOutcome, HookError>;
    async fn after_message(
        &self, msg: &Message, caps: &Capabilities,
    ) -> Result<HookOutcome, HookError>;
    async fn on_event(&self, event: &AgentEvent, caps: &Capabilities) -> Result<(), HookError>;
    async fn on_stop(
        &self, reason: &StopReason, caps: &Capabilities,
    ) -> Result<StopOutcome, HookError>;
}

pub enum HookOutcome { Continue, Cancel, Replace(Box<dyn Any + Send>), Skip }
pub enum StopOutcome { Allow, Block(String), ForceContinue }
```

### 6.12 Compactor

```rust
#[async_trait]
pub trait Compactor: Send + Sync {
    async fn should_compact(&self, conv: &Conversation, budget: &TokenBudget) -> bool;
    async fn compact(
        &self, conv: &mut Conversation, caps: &Capabilities,
    ) -> Result<Usage, CompactError>;
    fn preserves_task_anchors(&self) -> bool;
}

pub struct TokenBudget {
    pub context_window: u32,
    pub max_output_tokens: u32,
    pub effective_limit: u32,   // window - max(output, 20K)
    pub task_budget_remaining: i64, // 跨 compact 累计
}
```

### 6.13 UiSink 与交互面板协议

> **设计动机（review 修订）**：原 UiSink 只有 4 个方法（emit/ask/prompt/verify_prompt），缺少各种可交互面板的细节和 schema 协议设计。综合三项目调研：metacodes 的 `UiRequest` union（4 变体：ask_question/permission/plan_approval/custom）最干净，claude-code 的 AskUserQuestion tool schema（options/header/multiSelect）最丰富，pi 的 ExtensionUIContext（select/confirm/input/editor/notify）最灵活。alfred 采用 **`UiRequest`/`UiResponse` union 协议**——进程内 TUI 与进程外 SSE/WebSocket 共用同一协议，支持 6 种交互面板。

#### 6.13.1 UiSink trait

```rust
#[async_trait]
pub trait UiSink: Send + Sync {
    /// 事件流推送（单向，不需要响应）
    async fn emit(&self, event: &AgentEvent);
    /// 统一交互入口（所有需要用户响应的交互都走这里）
    async fn interact(&self, req: &UiRequest) -> UiResponse;
}
```

- `emit` 是单向事件推送，不阻塞。
- `interact` 是 request-response 模式，阻塞等待用户响应（带超时，见 §21.2）。
- 进程内 TUI 实现：`interact` 直接渲染 ratatui 组件并等待输入。
- 进程外 SSE 实现：`interact` 发送 SSE 事件 + `oneshot::channel` 等待 `POST /respond`（见 §21.2）。

#### 6.13.2 UiRequest / UiResponse union（6 种交互面板）

借鉴 metacodes 的具名 union 变体 + `custom` escape hatch：

```rust
pub enum UiRequest {
    /// 1. 权限确认面板
    PermissionAsk(PermissionAskRequest),
    /// 2. 用户问答面板（多选/单选/自由输入）
    UserQuestion(UserQuestionRequest),
    /// 3. 计划审批面板
    PlanApproval(PlanApprovalRequest),
    /// 4. 验证确认面板
    VerificationPrompt(VerificationPromptRequest),
    /// 5. 文件编辑面板
    FileEditor(FileEditorRequest),
    /// 6. 自定义面板（L2 escape hatch，插件可扩展）
    Custom(CustomUiRequest),
}

pub enum UiResponse {
    Permission(PermissionResponse),
    Question(QuestionResponse),
    PlanApproval(PlanApprovalResponse),
    Verification(VerificationResponse),
    Editor(EditorResponse),
    Custom(serde_json::Value),
    /// 用户取消/超时
    Cancelled { reason: CancelReason },
}

pub enum CancelReason { UserCancelled, Timeout, Disconnected }
```

#### 6.13.3 面板 1：权限确认（PermissionAsk）

```rust
pub struct PermissionAskRequest {
    pub tool_name: String,
    pub scope: PermissionScope,          // Read/Write/Exec/Net/Mcp
    pub target: String,                  // 路径/命令/url
    pub input: serde_json::Value,        // tool input 原始值
    pub risk_level: RiskLevel,           // 风险等级（影响默认选项）
    pub options: Vec<PermissionOption>,  // 可选操作
}

pub enum RiskLevel { Safe, Low, Medium, High, Critical }

pub struct PermissionOption {
    pub label: String,                   // "Allow once" / "Always allow" / "Deny"
    pub action: PermissionAction,
    pub is_default: bool,                // 默认选中（fail-safe: deny 为 default）
}

pub enum PermissionAction {
    AllowOnce,
    AlwaysAllow { scope_pattern: String },  // 持久化到 permission store
    DenyOnce,
    AlwaysDeny { scope_pattern: String },
}

pub struct PermissionResponse {
    pub action: PermissionAction,
    pub remember: bool,                  // 是否持久化决策
}
```

#### 6.13.4 面板 2：用户问答（UserQuestion）

借鉴 claude-code AskUserQuestion 的 options/header/multiSelect schema：

```rust
pub struct UserQuestionRequest {
    pub questions: Vec<Question>,
}

pub struct Question {
    pub header: String,                  // 短标签（max 12 chars），用作回答 key
    pub question: String,                // 完整问题文本
    pub options: Vec<QuestionOption>,    // 2-4 个选项
    pub multi_select: bool,              // true = 多选，false = 单选
    pub allow_other: bool,               // true = 附加 "Other" 自由输入选项
    pub required: bool,                  // 是否必答
}

pub struct QuestionOption {
    pub label: String,                   // 显示文本（1-5 words）
    pub description: String,             // 选项说明
    pub value: String,                   // 选中后的值
}

pub struct QuestionResponse {
    pub answers: HashMap<String, QuestionAnswer>,  // key = header
}

pub enum QuestionAnswer {
    Selected(Vec<String>),               // 选中的 value 列表（multi_select 时多个）
    Other(String),                       // 自由输入
    Skipped,                             // 非必答时跳过
}
```

#### 6.13.5 面板 3：计划审批（PlanApproval）

```rust
pub struct PlanApprovalRequest {
    pub plan_markdown: String,           // 计划内容（Markdown 渲染）
    pub kg_step_count: usize,            // KG DAG 步骤数（0 = 非 DAG 计划）
    pub estimated_steps: Vec<PlanStepSummary>,  // 步骤摘要
    pub options: Vec<PlanApprovalOption>,
}

pub struct PlanStepSummary {
    pub title: String,
    pub description: String,
    pub estimated_duration: Option<String>,
}

pub struct PlanApprovalOption {
    pub label: String,                   // "Approve" / "Approve & Auto-execute" / "Reject" / "Modify"
    pub action: PlanAction,
    pub is_default: bool,
}

pub enum PlanAction {
    Approve,                             // 批准，手动逐步执行
    ApproveAndAutoExecute,               // 批准并自动执行全部步骤
    Reject { reason: String },           // 拒绝，注入反馈
    Modify,                              // 用户修改计划（打开编辑器）
}

pub struct PlanApprovalResponse {
    pub action: PlanAction,
    pub modified_plan: Option<String>,   // Modify 时的修改后计划
}
```

#### 6.13.6 面板 4：验证确认（VerificationPrompt）

```rust
pub struct VerificationPromptRequest {
    pub spec_summary: String,            // 验收标准摘要
    pub evidence: Vec<EvidenceSummary>,  // 已收集的证据
    pub inconclusive_count: usize,       // 无法判定的检查数
    pub options: Vec<VerificationOption>,
}

pub struct EvidenceSummary {
    pub check_name: String,
    pub passed: bool,
    pub output_snippet: String,          // 输出片段
}

pub struct VerificationOption {
    pub label: String,                   // "Accept" / "Reject" / "Run more checks"
    pub action: VerificationAction,
}

pub enum VerificationAction {
    Accept,                              // 接受当前结果（覆盖 Inconclusive）
    Reject { reason: String },           // 拒绝，注入反馈继续 loop
    RunMoreChecks { additional: Vec<String> },  // 追加检查
}

pub struct VerificationResponse {
    pub action: VerificationAction,
}
```

#### 6.13.7 面板 5：文件编辑（FileEditor）

借鉴 pi 的 `editor()` + `setEditorComponent`：

```rust
pub struct FileEditorRequest {
    pub file_path: String,
    pub initial_content: String,         // 预填充内容
    pub language: Option<String>,        // 语法高亮语言
    pub read_only: bool,                 // true = 仅查看，false = 可编辑
    pub instructions: Option<String>,    // 编辑指引（如 "修改此函数实现..."）
}

pub struct EditorResponse {
    pub content: String,                 // 编辑后内容
    pub saved: bool,                     // 是否保存（false = 取消）
}
```

#### 6.13.8 面板 6：自定义面板（Custom）

L2 escape hatch，插件可注册自定义交互面板（借鉴 metacodes `custom` 变体）：

```rust
pub struct CustomUiRequest {
    pub kind: String,                    // 面板类型标识（插件注册）
    pub title: String,
    pub payload: serde_json::Value,      // 面板特定数据（插件自定义 schema）
    pub schema: Option<serde_json::Value>, // 响应 schema（JSON Schema，可选校验）
}

// Custom response 是自由的 serde_json::Value，由插件自行解析
```

- 插件通过 `UiSink::interact(Custom(...))` 发起自定义交互。
- 进程内 TUI：插件注册的 `CustomPanelRenderer` trait 渲染。
- 进程外 SSE：`payload` + `schema` 序列化到 SSE，客户端按 `kind` 路由到自定义渲染器。

#### 6.13.9 交互面板超时与降级

所有 `interact` 调用带超时（§21.2）：

| 面板 | 默认超时 | 超时降级 |
|---|---|---|
| PermissionAsk | 300s | Deny（fail-safe）+ suspend |
| UserQuestion | 120s | 返回 `Cancelled(Timeout)`，agent 视为无输入 |
| PlanApproval | 600s | 返回 `Cancelled(Timeout)` → Reject + suspend |
| VerificationPrompt | 300s | Inconclusive，agent 继续 loop |
| FileEditor | 600s | 返回 `Cancelled(Timeout)` + suspend |
| Custom | 由插件指定 | 由插件指定降级行为 |

### 6.14 AgentEvent（事件流统一类型）

```rust
pub enum AgentEvent {
    MessageStart { role: Role },
    MessageDelta { text: String },
    MessageStop,
    ToolCall(ToolCall),
    ToolResult(ToolResult),
    /// 交互面板即将弹出（通知，非请求响应——响应走 UiSink::interact）
    UiPending { panel: UiPanelKind },
    TaskStart { task_id: TaskId },
    TaskProgress { task_id: TaskId, update: String },
    TaskDone { task_id: TaskId },
    TaskFailed { task_id: TaskId, error: String },
    VerificationResult(VerificationResult),
    MemoryRecall { entries: Vec<ScoredEntity> },
    Usage(Usage),
    SteerInjected { text: String },
    InterruptProcessed { text: String },
    FollowUpStarted { text: String },
    ContinueResumed { interruption_point: String },  // /continue 续跑通知（§19.7）
    Error { class: ErrorClass, message: String, context: serde_json::Value },
    Done { evidence: Option<Vec<Evidence>> },
}

/// 交互面板类型标识（用于 UiPending 事件通知）
pub enum UiPanelKind {
    PermissionAsk,
    UserQuestion,
    PlanApproval,
    VerificationPrompt,
    FileEditor,
    Custom(String),
}
```

### 6.15 McpRegistry

```rust
#[async_trait]
pub trait McpRegistry: Send + Sync {
    async fn list_servers(&self) -> Vec<McpServerInfo>;
    async fn list_tools(&self, server: &str) -> Result<Vec<ToolDefinition>, McpError>;
    async fn call_tool(&self, server: &str, name: &str, input: serde_json::Value, caps: &Capabilities) -> Result<ToolResult, McpError>;
    async fn list_resources(&self, server: &str) -> Result<Vec<McpResource>, McpError>;
    async fn read_resource(&self, server: &str, uri: &str) -> Result<Vec<u8>, McpError>;
    fn register_server(&self, config: McpServerConfig);
    async fn reconnect(&self, server: &str) -> Result<(), McpError>;
}

pub struct McpServerConfig {
    pub name: String,
    pub transport: McpTransport,
    pub auth: Option<McpAuth>,
}

pub enum McpTransport {
    Stdio { command: String, args: Vec<String>, env: HashMap<String, String> },
    Sse { url: String, headers: HashMap<String, String> },
    Http { url: String, headers: HashMap<String, String> },
    WebSocket { url: String, headers: HashMap<String, String> },
}
```

### 6.16 FileSystem / Shell / ExecutionEnv

```rust
#[async_trait]
pub trait FileSystem: Send + Sync {
    async fn read(&self, path: &Path) -> Result<Vec<u8>, FsError>;
    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), FsError>;
    async fn list(&self, dir: &Path, pattern: &str) -> Result<Vec<PathBuf>, FsError>;
    async fn exists(&self, path: &Path) -> bool;
    async fn metadata(&self, path: &Path) -> Result<FileMetadata, FsError>;
}

#[async_trait]
pub trait Shell: Send + Sync {
    async fn execute(&self, cmd: &CommandSpec, opts: &ShellOpts) -> Result<ShellOutput, ShellError>;
    fn supported_shells(&self) -> &[ShellKind]; // Bash / PowerShell / Zsh
}

#[async_trait]
pub trait ExecutionEnv: Send + Sync {
    fn cwd(&self) -> &Path;
    fn env_vars(&self) -> &HashMap<String, String>;
    fn platform(&self) -> Platform;
}
```

### 6.17 ModelCatalog 与 ModelRouter（模型能力选择）

> **设计动机（review 修订）**：原设计缺少 agent 按任务复杂度指定 model 的能力。复杂任务应交给更强模型，简单任务用小模型省 token——这是生产级 agent SDK 的核心诉求。综合三项目调研：pi 的 per-model `thinkingLevelMap`/`thinkingFormat` 最成熟，claude-code 的 big/small 路由（WebSearch→Haiku）最实用，metacodes 的 `model_switch_compact`（切小窗前旧模型摘要）最精细。alfred 集三者之长，并新增**按任务复杂度自动路由**（三者均未实现）。

#### 6.17.1 ModelDesc — 模型能力描述

```rust
pub struct ModelDesc {
    pub id: String,                         // "claude-sonnet-4-20250514"
    pub provider: String,                   // "anthropic"
    pub display_name: String,               // "Claude Sonnet 4"
    pub tier: ModelTier,                    // 能力分级
    pub context_window: u32,
    pub max_output_tokens: u32,
    pub pricing: Pricing,                   // 输入/输出/缓存单价
    pub caps: ModelCaps,                    // 能力位
    pub thinking: ThinkingSpec,             // reasoning_effort 配置
    pub aliases: Vec<String>,               // ["sonnet", "claude-sonnet"] 短名
}

pub enum ModelTier {
    Flagship,   // 最强（Opus/GPT-4o级），复杂推理/架构
    Standard,   // 主力（Sonnet级），日常任务
    Fast,       // 快速（Haiku级），简单/后台
    Reasoning,  // 推理特化（o1/o3级），深度思考
}

pub struct ModelCaps {
    pub supports_vision: bool,
    pub supports_tool_use: bool,
    pub supports_cache_control: bool,
    pub supports_parallel_tool_use: bool,
    pub supports_thinking: bool,
    pub supports_json_mode: bool,
}

pub struct Pricing {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cache_write_per_mtok: f64,
    pub cache_read_per_mtok: f64,
}
```

#### 6.17.2 ThinkingSpec — per-model reasoning_effort

借鉴 pi 的 `thinkingLevelMap` + `thinkingFormat`，每个 model 声明自己支持的思考级别和 provider-specific 格式：

```rust
pub struct ThinkingSpec {
    pub format: ThinkingFormat,             // 如何把 effort 映射到 provider 参数
    pub level_map: ThinkingLevelMap,        // 抽象 level → provider-specific 值
    pub default_level: ThinkingLevel,
}

pub enum ThinkingFormat {
    /// Anthropic reasoning_effort: 直接传 "low"/"medium"/"high"
    AnthropicReasoningEffort,
    /// OpenAI o-series: effort 参数 + reasoning.summary
    OpenAiReasoning,
    /// DeepSeek: thinking_budget 参数
    DeepSeekBudget,
    /// 通用 chat-template 注入
    ChatTemplate(String),
    /// 不支持思考
    None,
}

/// 抽象思考级别（统一接口，跨 provider）
pub enum ThinkingLevel {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

/// per-model 级别映射（null = 不支持该级别）
pub struct ThinkingLevelMap {
    pub off: Option<String>,
    pub minimal: Option<String>,
    pub low: Option<String>,
    pub medium: Option<String>,
    pub high: Option<String>,
    pub xhigh: Option<String>,
    pub max: Option<String>,
}

impl ThinkingSpec {
    /// 把抽象 level 钳制到该 model 支持的最近级别
    pub fn clamp_level(&self, requested: ThinkingLevel) -> ThinkingLevel { ... }
    /// 解析为 provider-specific 参数值
    pub fn resolve(&self, level: ThinkingLevel) -> Option<String> { ... }
}
```

#### 6.17.3 ModelCatalog — 模型注册表

```rust
pub struct ModelCatalog {
    models: RwLock<Vec<ModelDesc>>,
}

impl ModelCatalog {
    pub fn register(&self, desc: ModelDesc);
    pub fn get(&self, id_or_alias: &str) -> Option<&ModelDesc>;
    pub fn by_tier(&self, tier: ModelTier) -> Vec<&ModelDesc>;
    pub fn resolve_alias(&self, alias: &str) -> Option<&str>;  // "sonnet" → "claude-sonnet-4-..."
    /// 从 provider /v1/models 端点动态探测并更新（借鉴 metacodes catalog）
    pub async fn refresh_from_provider(&self, provider: &dyn Provider) -> Result<(), Error>;
}
```

- 启动时从内置 `default_catalog.toml` 加载，再从各 provider 的 `/v1/models` 探测补充。
- `max_tokens` 优先级：CLI override > catalog > provider 探测 > fallback 16384（借鉴 metacodes）。

#### 6.17.4 ModelRouter — 路由策略

```rust
pub struct ModelRouter {
    catalog: Arc<ModelCatalog>,
    config: RouterConfig,
}

pub struct RouterConfig {
    pub default_model: String,
    pub fallback_model: Option<String>,
    /// 按任务类型路由（借鉴 claude-code big/small）
    pub task_routing: HashMap<TaskCategory, String>,
    /// 按复杂度自动路由（alfred 新增）
    pub complexity_routing: ComplexityRouting,
    /// subagent 默认 model（未指定时继承父 vs 用独立小模型）
    pub subagent_model: SubagentModelPolicy,
}

pub enum TaskCategory {
    WebSearch,      // → Fast model（借鉴 cc: Haiku）
    BackgroundJob,  // → Fast model
    CodeEdit,       // → Standard model
    Architecture,   // → Flagship model
    Verification,   // → Standard model（只读检查）
    DeepReasoning,  // → Reasoning model
}

pub struct ComplexityRouting {
    pub enabled: bool,
    /// 复杂度评估器（基于任务描述启发式或 LLM 预判）
    pub assessor: ComplexityAssessor,
    pub rules: Vec<ComplexityRule>,
}

pub enum ComplexityAssessor {
    /// 启发式：关键词/长度/工具数评估（零额外 LLM call）
    Heuristic,
    /// LLM 预判：用 Fast model 快速分类（额外 1 次 cheap call，计入 task_budget_remaining）
    LlmPrejudge { model: String },
}

pub struct ComplexityRule {
    pub complexity: Complexity,
    pub model: String,
    pub thinking: ThinkingLevel,
}

pub enum Complexity { Simple, Moderate, Complex }

pub enum SubagentModelPolicy {
    Inherit,                    // 继承父 agent model（claude-code 行为）
    UseDefault,                 // 用 default_model（metacodes 行为）
    UseSpecified(String),       // 固定 subagent model
}
```

#### 6.17.5 路由决策流程

```
AgentLoop.run(opts) 进入 build_request:
  ├─ model 来源优先级:
  │   1. opts.model 显式指定（最高优先级，subagent 场景）
  │   2. task_routing[task_category]（工具触发的类别路由）
  │   3. complexity_routing.assessor(task_desc) → rules 匹配
  │   4. config.default_model
  ├─ thinking_level 来源:
  │   1. opts.thinking_level 显式指定
  │   2. complexity_routing rules 中声明的 thinking
  │   3. model.thinking.default_level
  │   → clamp 到 model 支持的级别
  ├─ ModelRouter.resolve(model_id) → ProviderRequest.model + thinking 参数
  └─ 若 model context_window < 当前 conversation tokens:
      → 触发 model_switch_compact（见 §12.4）
```

#### 6.17.6 运行中切换 model

借鉴 metacodes `/model` + `model_switch_compact`：

- 用户 `/model <name>` 或 SDK `session.switch_model(name)` 触发。
- **model_switch_compact**：从大窗口切到小窗口时，先用**旧模型**做一次 inline compact（避免新模型装不下旧历史），再切换。
- `should_queue_model_switch_compact()` 判定：`previous.window > current.window`。
- 切换在 **inter-turn gap**（continue point 1）执行，不打断当前 turn。

---

## 7. Agent Loop 状态机

### 7.1 核心驱动器（无状态）

```rust
pub struct AgentLoop;

impl AgentLoop {
    pub fn run(
        sess: Arc<RwLock<Session>>,
        provider: Arc<dyn Provider>,
        tools: Arc<ToolRegistry>,
        caps: Capabilities,
        ui: Arc<dyn UiSink>,
        router: Arc<ModelRouter>,       // model 选择 + thinking 解析（见 §6.17）
        opts: LoopOptions,
    ) -> AgentStream;
}

pub type AgentStream =
    Pin<Box<dyn Stream<Item = Result<AgentEvent, Error>> + Send>>;

pub struct LoopOptions {
    pub max_iterations: u32,
    pub max_tokens: u32,
    pub cost_budget_usd: Option<f64>,
    pub model: Option<String>,              // 显式指定（None 时由 ModelRouter 决定）
    pub fallback_model: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,  // 显式指定（None 时由 router/model 决定）
    pub temperature: Option<f32>,
    pub prompt_config: PromptConfig,       // prompt 组装参数（section 开关/override），见 §8
    pub tool_choice: ToolChoice,
    pub acceptance_spec: Option<AcceptanceSpec>,
    pub goal: Option<GoalSpec>,
    pub task_dag_id: Option<DagId>,
    pub task_category: Option<TaskCategory>,    // 触发 task_routing（见 §6.17.4）
    pub max_same_tool_error: u32,     // default 3
    pub max_continuations: u32,       // default 3
    pub subagent_depth: u32,          // default 0（主 agent）
}
```

### 7.2 状态机（7 个 continue 点 + 四层熔断 + 完成判定门）

**continue 点定义**：
| 编号 | 名称 | 触发位置 | 语义 |
|---|---|---|---|
| 1 | inter-turn gap | 每轮开始 / tool 执行后回退 | drain steer/next_turn 队列，compact，build request |
| 2 | verification gate | end_turn + acceptance_spec | 调 VerificationEngine，Pass→Done / Fail→继续 |
| 3 | stop-blocked | on_stop 返回 Block | inject reason，继续 loop |
| 4 | force-continue | on_stop 返回 ForceContinue | 强制继续 loop |
| 5 | max-tokens | stop_reason=MaxTokens | inject "Continue"，续写限次 |
| 6 | tool-dispatch | has_pending_tool_use | 串行执行非并发安全工具 → Session.append → 回到 [continue 1] |
| 7 | error-recovery | stop_reason=Error/refusal | 分类降级恢复 |

**注入点术语**（见 §1 术语定义）：
- **inter-turn gap**：上一轮 tool/subagent IO 完成 → 下次 LLM call 前。Steer 注入点。
- **in-stream**：LLM streaming 中。Interrupt 注入点。
- **post-run**：agent Done 后。FollowUp 注入点。

```
START
  → [continue 1] INTER-TURN GAP:
      check_abort / check_budget / check_background
      → drain_steer_queue（见 §19）
      → drain_next_turn_queue
  → runAutoCompactIfNeeded（pre-sampling）
  → build_request:
      load_project_memory → kg_scoped_recall → task_frontier → build system_prompt
      → Conversation.render_for_provider() → ProviderRequest
  → provider.stream(req) → StreamChunk*     [IN-STREAM，Interrupt 可中断]
      │   （用户可 steer→排队 / interrupt→cancel）
      ├─ text delta → yield MessageDelta
      ├─ tool_use complete + read_only + concurrency_safe
      │   → [熔断1] ZeroGainTracker.check
      │   → [熔断2] SameToolErrorTracker.check
      │   → PermissionEngine.check → HookRegistry.before_tool_call
      │   → yield ToolCall → Tool.call(arena) → HookRegistry.after_tool_call
      │   → result.tool_updates → 延迟到 inter-turn gap 应用（见下）
      │   → maybePersistLargeToolResult
      │   → yield ToolResult → Session.append
      └─ stream end / interrupt cancel
          ├─ interrupt → Session.append(partial, interrupted=true)
          │   → Session.append(user) → yield InterruptProcessed → [continue 1]
          └─ stream end → parse stop
  → parse stop:
      ├─ end_turn + no tool_use:
      │   → HookRegistry.on_stop(EndTurn)
      │     ├─ Allow → acceptance_spec?
      │     │   ├─ yes → [continue 2] VerificationEngine.verify
      │     │   │   → Pass=yield Done(evidence) / Fail=inject feedback → continue
      │     │   └─ no → yield Done → END
      │     ├─ Block(reason) → [continue 3] inject reason
      │     └─ ForceContinue → [continue 4]
      │   → on_stop hook: MemoryExtractor（自动蒸馏本 turn）
      ├─ max_tokens → [continue 5] inject "Continue" → max_continuations--
      ├─ has_pending_tool_use（不信任 stop_reason）:
      │   → [continue 6] 串行执行非并发安全工具 → Session.append
      │   → [INTER-TURN GAP] → 回到 [continue 1]
      └─ error/refusal → [continue 7] error_recovery（见 §12）
  → [POST-RUN] agent Done 后:
      → drain_follow_up_queue（见 §19）
        ├─ 非空 → 注入新 user message → 回到 START（新 run）
        └─ 空 → END
  → turn_end（span 平衡契约）
END
```

### 7.3 四层熔断

| 层 | 名称 | 触发条件 | 行为 | 借鉴 |
|---|---|---|---|---|
| 1 | SameToolErrorTracker | 同工具同错连续 N 轮（default 3） | yield Error + END | metacodes |
| 2 | ZeroGainTracker | 成功但零信息增益重复（result_hash 去误杀） | yield Error + END | metacodes |
| 3 | CostBudget | 累计成本 > cost_budget_usd | yield Error + END | metacodes |
| 4 | MaxIterations | 迭代次数 > max_iterations | yield Error + END | 通用 |

### 7.4 完成判定门

- `end_turn` 且无 tool_use 时，不直接 Done，先调 `VerificationEngine::verify(spec, caps)`。
- `Pass` → yield `Done(evidence)`。
- `Fail(evidence)` → inject failure feedback（"验证失败：测试 X 未通过，证据如下..."），继续 loop。
- **done 是证据授权的状态转换**。

---

## 8. Prompt 工程与动态组装

### 8.0 权威关系：PromptRegistry 是唯一组装器

system prompt 的唯一权威来源是 `PromptRegistry`（§8.2）。`LoopOptions.prompt_config` 不是完整的 system prompt，而是**组装参数**：

```rust
pub struct PromptConfig {
    pub section_overrides: HashMap<String, String>,  // 覆盖指定 section 内容
    pub disabled_sections: HashSet<String>,          // 禁用指定 section
    pub output_style: Option<String>,                // 输出风格覆盖
    pub plan_mode: bool,                             // 注入 PLAN_INSTRUCTIONS
}
```

- `AgentLoop` 在 `build_request` 阶段调用 `PromptRegistry::render(ctx, &opts.prompt_config)` 生成完整 system prompt。
- `PromptConfig.section_overrides` 优先级高于 registry 默认渲染，但低于 env `ALFRED_PROMPT_OVERRIDE_*`（A/B 实验）。
- 不存在 `SystemPromptSpec` 类型——上一版已废弃，由 `PromptConfig` 替代。

### 8.1 Section 列表（按缓存友好顺序）

```
[STATIC PREFIX — cacheScope: Global，跨用户共享缓存]
  INTRO → ROLE → PRINCIPLES → VERIFICATION_PROTOCOL → ACTIONS → TONE → OUTPUT_EFFICIENCY

[DYNAMIC — cacheScope: Session，单会话稳定]
  ENV(cwd/git/platform/date) → PROJECT_CONTEXT(tree/deps) → MEMORY_RECALL
  → TASK_FRONTIER → GOAL → PLAN_INSTRUCTIONS(if mode=plan)
  → SESSION_GUIDANCE(AskUserQuestion/Agent/fork/skills/verification flags)

[TOOLS — cacheScope: Session + deferred]
  IMMEDIATE_TOOLS(Read/Grep/Bash/Edit) → DEFERRED_TOOLS(MCP/Skill/ToolSearch)
```

### 8.2 Section Registry

```rust
pub struct PromptRegistry {
    sections: Vec<Box<dyn PromptSection>>,
    session_cache: RwLock<HashMap<String, String>>,  // session scope 缓存
}

pub trait PromptSection: Send + Sync {
    fn name(&self) -> &str;
    fn cache_scope(&self) -> CacheScope;
    fn render(&self, ctx: &PromptCtx) -> String;
    fn is_dynamic(&self) -> bool;
}

pub struct PromptCtx<'a> {
    pub session: &'a Session,
    pub caps: &'a Capabilities,
    pub opts: &'a LoopOptions,
}
```

- `/clear` 和 `/compact` 时清 session scope 缓存，保留 global scope。
- schema 缓存：tool schema 按 `cache_scope` 缓存，防 GB flip churn。

### 8.3 Boundary 哨兵

每个 section 输出用 `---boundary:{name}:{cache_scope}---` 分隔。provider 请求时，根据 `cache_control` 字段在 boundary 处放置 cache breakpoint。

### 8.4 Deferred Tool Loading

- MCP 工具和 Skill 默认 `deferred: true`——schema 不进 system prompt。
- agent 调用 `ToolSearch` 工具按关键词检索 → 才加载具体 schema。
- 节省 ~11K token（cc 实测）。

### 8.5 动态注入时机

```
每轮 build_request：
  1. 静态前缀从 registry 取（global cache 命中）
  2. ENV section：cwd/git status/platform/date/timezone
  3. PROJECT_CONTEXT：从 KG 取 ProjectTree + DepGraph 摘要
  4. MEMORY_RECALL：kg_scoped_recall（BM25+相关性门）
  5. TASK_FRONTIER：task_frontier(dag_id)
  6. GOAL：goal_spec.description + acceptance_criteria
  7. PLAN_INSTRUCTIONS：mode=plan 时注入
  8. SESSION_GUIDANCE：运行时 flags 收敛到单 section
  9. TOOLS：immediate 全量 + deferred 仅名称
```

### 8.6 Prompt Override

- `ALFRED_PROMPT_OVERRIDE_<section>=base64(...)` 可覆盖任意 section（A/B 实验）。

---

## 9. Plan 模式全生命周期

### 9.1 数据结构

```rust
pub struct ProposedPlan {
    pub title: String,
    pub steps: Vec<PlanStep>,
    pub truncated: bool,
}
pub struct PlanStep {
    pub text: String,
    pub deps: Vec<usize>,  // 依赖 step index（fan-out/join）
}
pub struct CommittedPlan {
    pub dag_id: DagId,
    pub root_task_id: TaskId,
    pub steps_committed: usize,
    pub incomplete: bool,
}
```

### 9.2 双通道 plan 呈现

- **XML 主路径**：模型输出 `<proposed_plan>...</proposed_plan>` 块，`PlanParser::extract` 解析（标签整行独占，多块取最后，未闭合自动闭合）。
- **文件兜底**：`{home}/.alfred/plans/{adj-noun}.md`。

### 9.3 生命周期状态机

```
Idle → EnterPlanMode → Planning（每轮注入 PLAN_MODE_INSTRUCTIONS）
  → 模型输出 <proposed_plan> → PlanExtracted
  → 审批（Accept/Reject/Edit）
    ├─ Accept → PlanCommit → KG DAG → ExitPlanMode → Executing
    │   → task_frontier 注入 → TaskUpdate 闭合 → auto-unlock → PlanComplete
    ├─ Reject → 留 Planning → 修改重新提交
    └─ Edit → UiSink::interact(FileEditor) 编辑 → 重新 Extract
  → 挂起 → SuspendInfo 落盘 → resumeRun 续跑
  → 跨 session 恢复 → KG frontier 恢复
```

### 9.4 权限约束

- mode=plan：全 deny + plan 文件特许写（even readonly bash deny）。
- ExitPlanMode 后恢复原 mode。

### 9.5 可选多 agent plan 生成

- `plan_generation_strategy: Parallel | Sequential | Single`
- Parallel：spawn Explore agent（只读感知）+ Plan agent（规划）并行，合并 plan。

### 9.6 进度跟踪与 auto-unlock

- `TaskUpdate` 闭合任务 → KG 更新 DAG → 依赖此任务的 step auto-unlock → 新 frontier。
- compact 时任务锚保底。

---

## 10. 记忆系统与知识蒸馏

### 10.1 三通道

**通道 A · 项目记忆（CLAUDE.md）**：层级加载（全局→用户→项目→子目录），每轮注入 `PROJECT_CONTEXT`。

**通道 B · 自管记忆（AutoMem）**：模型通过 `MemoryStore` 工具自管 markdown。稳定 upsert（ID-based）。`autosync`：Write/Edit memdir 后自动 upsert 入 KG。

**通道 C · 图记忆（KG）**：实体-关系图，`kg_scoped_recall`（BM25 + 相关性门：绝对地板 + 相对衰减）。存储：sqlite + hnswlib。

### 10.1b 记忆层级（MemoryLevel）

每条 `MemoryEntry` 标注层级，控制可见范围和共享程度：

| 层级 | 字段值 | 存储位置 | 用途 |
|---|---|---|---|
| Session | `session` | 内存 / session 临时目录 | 临时上下文，会话结束即丢弃 |
| Project | `project` | `.alfred/memory/` (git 跟踪) | 项目级共享知识（架构决策、API 约定） |
| **ProjectGroup** | `project_group` | `~/.alfred/memory/groups/<group>/` | **跨项目共享**：同一人的多个关联项目共享编码习惯、风格偏好、通用 pitfall |
| User | `user` | `~/.alfred/memory/` | 用户全局偏好（跨所有项目） |

**ProjectGroup 配置**：在 `.alfred/config.toml` 中声明 `memory.project_group = "rust-async"`，同一 group 的项目共享 `project_group` 层级记忆。未声明则不参与跨项目共享。

**召回过滤**：`RecallScope.max_level` 控制召回上限。例如 `max_level = Some(Project)` 只召回 Session + Project 层级，不拉取 ProjectGroup/User 级别（减少噪音）。

### 10.2 自动蒸馏

**MemoryExtractor**（每轮 on_stop hook）：
```
forked agent 回顾本 turn transcript
  → 提取：关键决策、pattern、pitfall、API 用法
  → store_auto + kg_upsert
```

**MemoryConsolidator**（跨 session 后台）：
```
触发：时间 ≥ 24h 且 sessions ≥ 5（可配置）
  → forked agent 回顾多 session MemoryEntry
  → 整合：合并重复、修剪过时、提炼通用知识/规范
  → kg_upsert（supersedes 边标记旧实体过时）
  → 生成规范文档
```

**SkillCrystallizer**（从 trajectory 蒸馏 skill）：
```
session 结束 / 用户触发 / autoDream 后
  → 回顾 trajectory → 识别可复用模式
  → 生成 SKILL.md 草稿 → 验证 → 版本化存储
  → 后续 session skill 加载包含 crystallized
```

**SkillImprover**（全自动 hook）：
```
每轮 after_tool_call hook
  → 检测用户纠正模式 → 匹配已有 skill
  → 建议改进 + 可选自动重写 SKILL.md → 版本化
```

### 10.3 记忆读取时机

```
每轮 build_request 之前：
  1. load_project_memory(cwd)
  2. kg_scoped_recall(上下文关键词, scope)
  3. task_frontier(dag_id)
  4. 注入 system_prompt { project_context, memory_recall, task_frontier }
```

### 10.4 记忆写入时机

```
loop 执行中：
  - MemoryStore 工具写入 → autosync 入 KG
  - plan 审批 → task_commit_dag → KG
  - task 完成 → task_update → DAG 更新

loop 结束（on_stop hook）：
  - MemoryExtractor 自动提取
  - SkillImprover 检测纠正

session 结束 / 后台定时：
  - MemoryConsolidator 跨 session 整合
  - SkillCrystallizer 蒸馏 skill
```

### 10.5 文档化反向输出

- `export_docs(scope) → Vec<DocSection>`：KG→markdown。
- `export_dag(dag_id) → GraphViz DOT`：任务 DAG 可视化。
- autoDream 生成规范文档。

### 10.6 Compact 数据流（投影式 + 任务锚 + 五级降级）

```
pre-sampling 每 turn：
  effective = window - max(out, 20K)
  auto_threshold = effective - 13K
  block_threshold = effective - 3K

  context_tokens > auto_threshold → compact
  context_tokens > block_threshold → emergency full compact

五级降级：
  1. microCompact：tool_use_id 级（清单个 tool_result）
  2. compactWithSummary：forked agent 9 段摘要
     → 纯投影（boundary 推进，原始不删）+ 任务锚
     → clearToolResultAt：tool_result 原地替换为摘要
  3. contextCollapse：丢弃最早 N 条非任务锚消息
  4. reactiveCompact：prompt-too-long 时强制
  5. keepRecent：只保留最近 N 条（fallback）
```

**任务锚保底**：compact 时 `buildTaskAnchor(dag_id)` 获取 in_progress 任务，任务相关消息标记为锚不被压缩，任务摘要硬追加到 summary 尾。

---

## 11. Token 预算与上下文窗口

### 11.1 估算（校准启发式）

- ASCII: `len / 4`；CJK: 1 码点 ≈ 1 token（实测校准）。
- JSON: `len / 2`；image: 固定 token 数。
- usage 锚点：input + cache_read + cache_write + output，锚点后增量估算。

### 11.2 预算维度

- `cost_budget_usd`（USD 闸门）——**跨 run 累计不重置**（session 级生命周期）。
- `task_budget_remaining`（token）——**跨 compact 减扣，跨 run 不重置**（session 级生命周期）。FollowUp 触发新 run 时继承剩余预算；前 run 耗尽则 FollowUp 无法执行（yield Error）。
- `max_iterations`——**单 run 限**，每次新 run（含 FollowUp）重置。
- **compact 的 forked agent 摘要调用计入 `task_budget_remaining`**：compactWithSummary 的 LLM 调用按实际 usage 减扣。
- **MemoryExtractor / MemoryConsolidator 的 forked agent 调用不计入** `task_budget_remaining`（后台蒸馏，非主 loop 预算）。
- **VerificationAgent 的 LLM 调用计入** `task_budget_remaining`（属于主 loop 完成判定）。

### 11.3 Tool Result 体积控制

- `MAX_TOOL_RESULT_BYTES`（window/8，clamp [8K, 64K]）。
- 超限 → 落盘 session 临时目录 → 返回 head/tail 预览 + 引用。
- `enforceToolResultBudget` 跨 turn 跟踪。

### 11.4 context_pressure 4 级

`Low` / `Medium` / `High` / `Critical`——注入 system prompt 让 agent 感知压力。

---

## 12. 错误恢复与弹性容错

### 12.1 错误分类

```rust
pub enum ErrorClass {
    Retryable { backoff: Backoff, max_retries: u32 },
    ContextOverflow { strategy: OverflowStrategy },
    MaxOutputTokens { strategy: TokensStrategy },
    FallbackModel { target: String },
    StreamingFailure { fallback: StreamingFallback },
    Irreversible,
    NeedsUserIntervention,
}
```

### 12.2 重试策略

- 指数退避 + jitter：base=500ms，cap=32s，Retry-After 优先。
- 最大重试：10（env 可覆盖）。
- 529 专用：3 次后触发 fallback model。

### 12.3 Context Overflow 恢复

```
1. microCompact → retry
2. compactWithSummary → retry
3. 逐步删老 history（投影式，原始不删）→ retry
4. reactiveCompact（强制）→ retry
5. surface error
```

### 12.4 Fallback Model

- `fallback_model` 存在时，529×3 → 切 fallback model → 重新 stream。
- **model_switch_compact**（§6.17.6）：切小窗前用旧模型做一次 inline compact，避免新模型装不下旧历史。判定条件 `previous_window > current_window`，在 inter-turn gap 执行。

### 12.5 Streaming → Non-Streaming 降级

- streaming 失败（529/404/watchdog）→ non-streaming fallback。

### 12.6 Withhold 机制

- 错误不立即泄漏给 SDK caller/UiSink，先尝试恢复。
- 恢复失败才 yield `AgentEvent::Error`。

### 12.7 防死循环

- `has_attempted_reactive_compact` 标志防 compact→PTL→hook→compact 螺旋。

### 12.8 Tool 错误

- `MAX_SAME_TOOL_ERROR=3` 熔断。
- tool panic → `ToolError::Internal` → yield Error event，不崩溃 loop。

### 12.9 错误信息保真

- `last_error` 记录错误现场（HTTP body + context）。
- 传播：`Error → AgentEvent::Error { class, message, context } → UiSink::emit`。

---

## 13. 沙箱安全引擎

### 13.1 统一引擎

`SandboxEngine` trait 定义见 §6.7。本节描述其实现策略。

### 13.2 文件沙箱

- realpath 归一化防软链穿越。
- denyWrite 优先覆盖。
- 写默认拒读默认放。
- protected paths 永远 ask。

### 13.3 命令沙箱

- tree-sitter AST 分析 + dangerousPatterns + quoteContext + compoundStructure。
- `hasActualOperatorNodes` 消除 `find -exec \;` 误报。
- B1 unescape 修复转义绕过。

### 13.4 网络沙箱

- allowedDomains/deniedDomains 实际生效。
- WebFetch/WebSearch target 校验。
- **网络层协议**：非 LLM 网络请求优先 HTTP/3 → HTTP/2 → HTTP/1.1 逐级降级（§3.8 网络层设计）。
- **网络风暴防护**：全局并发上限 + per-host 并发上限 + RPS 速率限制 + 指数退避 + 熔断器（详见 §3.8 NetScheduler）。
- 沙箱在网络层之前生效：域名检查 → 沙箱策略评估 → NetScheduler 获取许可 → 发起请求。

### 13.5 平台覆盖

- macOS：Seatbelt sandbox-exec profile。
- Linux：bubblewrap `--ro-bind`/`--unshare-net`。
- Windows：AppContainer + 受限令牌。

### 13.6 Permission 与沙箱关系

- Permission 决策链：规则匹配 → tool `check_permission` → 沙箱策略评估 → `UiSink::interact(PermissionAsk)`（§6.13.3）。
- 沙箱是 permission 的子检查，fail-safe 默认拒。

---

## 14. 感知系统（五感）

### 14.1 Eye（眼睛）— 文件全貌

- `Read` / `Grep`（ripgrep）/ `Glob` / `ProjectTree`。
- `ProjectTree`：项目结构概览（持久化缓存 + 增量更新）。

### 14.2 Tactile（触觉）— 执行探查

- `Bash`（tree-sitter AST 安全分析）/ `PowerShell` / `REPL`。

### 14.3 Olfactory（嗅觉）— 结构化感知

- `LSP`：符号/定义/引用/诊断（多语言）。
- `AST`：tree-sitter 多语言 AST。
- `DependencyGraph`：模块/包依赖图（持久化缓存）。
- `CallGraph`：函数调用图（LSP + AST 合成，持久化缓存）。
- **LSP Warming**：建索引期间标记 `LspStatus::Warming`，避免误报。

### 14.4 Ear（耳朵）— 外部信息

- `WebFetch` / `WebSearch` / `Browser`（feature）。

### 14.5 Extension（扩展）— 工具自扩展

- `ToolResult.tool_updates`（借鉴 pi `addedToolNames`）。
- `ToolSearch`：延迟加载（借鉴 cc）。
- MCP：外部工具 server 动态注册。

### 14.6 项目全貌索引（防管中窥豹）

- 首次进入项目：扫描 `project_structure` + `dependency_graph` + `call_graph` → 存 KG。
- 增量更新（文件变更触发）。
- 每轮注入 `PROJECT_CONTEXT` 摘要到 system prompt。

---

## 15. 完成判定引擎

### 15.1 核心理念

done 是证据授权的状态转换，非 agent 自报。

### 15.2 确定性检查集

- `TestCheck` / `BuildCheck` / `LintCheck` / `TypeCheckCheck` / `ArtifactCheck` / `CustomCheck`。
- 插件包 `checks/` 可注入自定义检查。

### 15.3 Bounded LLM Judge（可选，非 veto）

- deterministic checks 有 veto 权，judge 仅参考。

### 15.4 VerificationAgent

VerificationAgent 是单一组件，在两种语境下复用：

- **单 agent 场景**（§15）：由 `VerificationEngine` 在完成判定门中 spawn（`subagent_depth=1`），只读，运行 `AcceptanceSpec` 的 `verification_agent` 检查。
- **军团场景**（§18.1）：由 `GoalCommander` 在最终验收阶段调用，运行同一 `AcceptanceSpec`，但作为独立角色（非 subagent_depth 限制），可访问 `SharedBattlefield`。

两种场景共用 `VerificationEngine::verify(spec, caps)` 入口，区别仅在 `Capabilities` 构造：
- 单 agent：`caps` 来自主 agent 裁剪（`clone_for_subagent`，只读）。
- 军团：`caps` 来自 `SharedBattlefield` 共享，含 `task_dag` 全貌。

强制约束（两种场景一致）：`Command run + Output observed`，禁止"读代码=验证"，`VERDICT: PASS|FAIL` 解析。

### 15.5 完成判定数据流

```
agent 声明完成（end_turn + no tool_use）
  → acceptance_spec?
    ├─ 否 → yield Done
    └─ 是 → VerificationEngine.verify(spec, caps)
        ├─ 确定性硬门（并行）→ 任何 Fail → inject feedback → 继续 loop
        ├─ 全 Pass → verification_agent? → VERDICT
        ├─ judge? → LLM judge
        └─ 综合 Pass → yield Done(evidence)
```

---

## 16. MCP 协议与外部集成

### 16.1 Transport

- stdio / SSE / HTTP / WebSocket。
- 配置：`.alfred/config.toml` 的 `[mcp]` 段 + 插件包 `mcp.json`。

### 16.2 OAuth 2.1 全栈

- PKCE / 自动发现 / token 刷新 / 安全存储。
- 远程 MCP server 一等公民。

### 16.3 Deferred Loading

- MCP 工具默认 `deferred: true`——schema 不进 system prompt。
- 经 `ToolSearch` 按需加载。

### 16.4 工具动态注册

- `McpSession.registerTools` → `ToolRegistry`，命名 `mcp__<server>__<tool>`。
- 支持 `ToolListChanged` 通知动态更新。

### 16.5 生命周期管理

- 指数退避重连（5 次，1s-30s）。
- SIGINT→SIGTERM→SIGKILL 进程清理。
- 连接超时 + memoize 缓存。

### 16.6 权限交互

- `mcp__server` / `mcp__server__*` / `mcp__server__tool` 规则语法。
- MCP 工具走标准 `PermissionEngine.check` 流程。

### 16.7 Channel 权限中继

- MCP server 可反向成为能力感知通道（如 Telegram 确认）。

---

## 17. 可观测性与遥测

### 17.1 日志

- `tracing` + `tracing-subscriber`。
- 4 级（debug/info/warn/err）+ 按模块过滤（`ALFRED_LOG="stream:debug,agent:info,*:warn"`）。
- 结构化字段（RequestId/span_id）。

### 17.2 Tracing Span

- `turn_begin`/`turn_end` span 平衡契约——每个 turn_begin 必须配 turn_end，异常终止由 run_end stop_reason 标明死因。
- `trace_id` + `depth` 嵌套。
- NDJSON 导出（供离线分析）。

### 17.2.1 EventSink（事件溯源）

- `EventSink` trait 定义在 `alfred-core/src/trace.rs`，`SqliteEventLog` 实现在 `alfred-infra/src/trace.rs`（WAL 模式）。
- `Capabilities.event_sink: Arc<dyn EventSink>` — 所有 crate 通过 caps 访问，core 无 rusqlite 依赖。
- `NoopEventSink` 为默认实现（测试/精简部署）。
- 事件类型：`LoopStarted`/`ToolDispatched`/`VerificationGate`/`FuseTriggered` 等，`agent_loop.rs` 在关键操作点调用 `trace_event()`。
- 数据恢复不由 EventSink 负责（由各 crate 的 SQLite 状态表保证），EventSink 仅用于可观测/可重放/黑盒测试。

### 17.3 遥测

- usage tracking（input/output/cache tokens）+ cost tracking（四维单价）。
- opt-in analytics。
- PII 分级（unsafe-by-default）。

### 17.4 录制/回放

- `--record` cassette：req/sse 成对录制。
- 回放测试：从 cassette 重放，不调真实 API。

### 17.5 调试工具

- `--dump-prompt`：导出完整 system prompt。
- `--dump-config`：导出合并后配置（标注每字段来源）。
- `--verbose`：详细日志。
- `/debug` 命令：运行时 dump 状态。
- `/model <name>` 命令：运行中切换 model（§6.17.6，触发 model_switch_compact）。
- `/continue [session_id]` 命令：中断恢复续跑（§19.7）。
- `/resume <session_id>` 命令：`/continue` 的别名（兼容 cc/pi 习惯）。

### 17.6 诊断

- `context_pressure` 4 级。
- `ZeroGainTracker` 诊断输出。
- `cache_stats`：cache miss 检测（missedTokens/missedCost/idleMs）。
- `last_error` 现场。

### 17.7 性能 Profiling

- `--profile`：TTFT / turn duration / tool duration。
- startup profiler。

---

## 18. 军团编排与一步到底交付

### 18.1 分层军团架构

```
GoalCommander（目标指挥官）
  ├─ 接收 Spec（目标 + 验收标准 + 约束）
  ├─ 分解为 TaskDAG（planner LLM 驱动）→ 落 KG
  ├─ 创建 AcceptanceSpec
  ├─ 分派给 OfficerAgent
  └─ 汇总 + 最终验收

OfficerAgent（编排官）
  ├─ 管理一组 SoldierAgent
  ├─ 任务依赖调度（DAG 并行）
  ├─ 跨 soldier 协调（SharedBattlefield）
  └─ 中间结果验收

SoldierAgent（士兵）
  ├─ 执行单个 TaskNode（AgentLoop 驱动）
  ├─ goal + acceptance_spec 注入
  └─ 结果上报 + evidence

VerificationAgent（验收官）
  ├─ 独立只读
  ├─ 运行 AcceptanceSpec
  └─ VERDICT: PASS|FAIL
```

### 18.2 SharedBattlefield

```rust
pub struct SharedBattlefield {
    pub messages: RwLock<Vec<SharedMessage>>,
    pub artifacts: RwLock<HashMap<ArtifactId, Artifact>>,
    pub task_dag: Arc<RwLock<TaskDAG>>,
    pub resource_locks: DashMap<ResourceId, AgentId>,
    pub event_bus: broadcast::Sender<SwarmEvent>,
}

/// 军团间共享消息——Message 的扩展，增加 from/visibility 字段
pub struct SharedMessage {
    pub inner: Message,               // 复用 §6.4 的 Message
    pub from: AgentId,                 // 发送者（框架强制设置，agent 不可伪造）
    pub to: Option<AgentId>,           // None = 广播，Some = 定向
    pub visibility: MessageVisibility, // 可见范围
    pub timestamp: DateTime<Utc>,
}

pub enum MessageVisibility {
    All,                    // 所有 agent 可见
    OfficerOnly,            // 仅编排官可见
    CommanderOnly,          // 仅指挥官可见
    DirectOnly,             // 仅 to 指定的 agent 可见
}

pub type AgentId = String;
pub type ArtifactId = String;
pub type ResourceId = String;
```

### 18.3 协议完整性

- **权限同步**：`leaderPermissionBridge`——soldier 权限询问转发给 officer/commander（非 deny 兜底）。
- **Lease 续期**：soldier 长任务定期心跳续租约，超时才释放。
- **递归 spawn**：`subagent_depth` 控制，默认 officer 可 spawn soldier，soldier 不可再 spawn。
- **伪造防御**：消息 `from` 字段由框架强制设置。

### 18.4 SwarmStrategy

- `Hierarchical`：GoalCommander → Officer → Soldier（默认）。
- `Centralized`：orchestrator 直管所有 soldier。
- `Peer`：多 agent 平等协作，黑板模式。

### 18.5 SpecDrivenDelivery

```toml
[goal]
description = "实现用户认证模块"
delivery_standard = "生产级，含测试和文档"

[[criteria]]
description = "所有测试通过"
check = "cargo test"

[[criteria]]
description = "无 clippy 警告"
check = "cargo clippy -- -D warnings"

[constraints]
max_cost_usd = 5.0
max_duration_min = 30
sandbox = "strict"
```

流程：用户提交 Spec → GoalCommander 分解 → 军团执行 → 确定性验收门 → 交付（产物 + evidence report）。

### 18.6 服务化

- `POST /goals { spec }` → `goal_id`。
- `GET /goals/:id/events` (SSE) → 任务进度 + 验证结果。
- `GET /goals/:id/evidence` → 验收证据报告。
- goal 状态持久化，可 resume。

---

## 19. 会话恢复与追加需求

### 19.1 跨进程挂起/恢复

> `/continue`（§19.7）是用户入口，`resumeRun` 是其内部子流程——当 `/continue` 检测到 `SuspendedResume` 中断点时调用 `resumeRun`。`resumeRun` 也可被 SDK 直接调用（无 `/continue` 命令场景）。

```
权限询问挂起 / Ctrl+B 后台
  → SuspendInfo { session_id, turn, pending_request, partial_state, timestamp } 落盘 suspend.json
  → 进程可退出

resumeRun(session_id)：
  1. 加载 suspend.json
  2. 恢复 Session（从 SessionStore + KG）
  3. 根据 partial_state 分场景恢复（见下）
  4. 从挂起点续跑
```

**分场景恢复策略**：

| 挂起场景 | partial_state 内容 | 恢复策略 |
|---|---|---|
| 权限询问（tool 执行前） | `PendingPermission { tool_call, request }` | 注入权限决策结果，从 tool 执行续跑（同 turn） |
| tool 执行中 | `PendingTool { tool_call, partial_result? }` | tool 执行已中断，注入 `ToolResult::Error(interrupted)`，继续 loop |
| **in-stream（LLM streaming 中）** | `PendingStream { partial_text, partial_tool_uses, yielded_count }` | **丢弃 partial**，重新发起完整 LLM call（不拼接已收到 token）。已 yield 的 `MessageDelta` 事件已送达消费者不可撤回，但 `Session` 不保存 partial assistant message。下一轮 LLM call 从完整 conversation 重新生成。 |
| subagent 执行中 | `PendingSubagent { subagent_session_id, task_id }` | subagent session 独立持久化，resume 时恢复 subagent 继续执行，主 agent 等待其结果 |

**in-stream suspend 恢复的数据完整性保证**：
- `SuspendInfo.partial_state` 记录已 yield 的 `MessageDelta` 数量（`yielded_count`），用于诊断。
- `Session.conversation` **不保存** partial assistant message——避免下次 LLM call 收到残缺上下文。
- resume 后重新 `build_request` → `provider.stream`，LLM 从完整 conversation 重新生成。
- 消费者（UI/SSE）可能看到重复的 `MessageDelta`（挂起前 partial + resume 后重生成），通过 `AgentEvent::ContinueResumed { interruption_point }` 标记通知消费者（§19.7）。

### 19.2 追加需求三种注入模式

| 模式 | 队列 | 注入时机 | 语义 | 是否中断当前 IO | 借鉴 |
|---|---|---|---|---|---|
| **Steer** | `steer_queue` | inter-turn gap | 追加/纠正需求 | **不中断**，排队等 IO 完成 | pi steer |
| **Interrupt** | `interrupt_channel` | in-stream | 紧急纠正 | **中断**当前 stream | cc abortController |
| **FollowUp** | `follow_up_queue` | post-run | 续跑新任务 | N/A（已 Done） | pi followUp |

### 19.3 数据结构

```rust
pub struct InjectionChannels {
    pub steer: mpsc::Receiver<SteerRequest>,
    pub interrupt: CancellationToken,
    pub follow_up: mpsc::Receiver<String>,
    pub next_turn: mpsc::Receiver<String>,
    pub mode: QueueMode,
    pub steer_propagation: SteerPropagation,
}

pub struct SteerRequest {
    pub text: String,
    pub propagate_to_subagent: Option<bool>,
}

pub enum QueueMode { All, OneAtATime }
pub enum SteerPropagation { None, ForwardToSubagent }
```

### 19.4 Steer 数据流（inter-turn gap 注入）

```
Turn N:
  ├─ LLM call N (streaming)
  │   ↓ 用户提交追加需求 → steer_queue.push(text)
  │   ↓ （不中断当前 stream）
  ├─ stream end → parse tool_use
  ├─ tool/subagent 执行中 (IO，不中断)
  │   ↓ （steer_propagation=ForwardToSubagent 时，同时 push 到 subagent）
  ├─ IO 完成 → Session.append(tool_results)
  ├─ turn_end
  │   ↓ ===== INTER-TURN GAP =====
  ├─ drain steer_queue:
  │   ├─ QueueMode::All → 合并全部为一条 user message
  │   ├─ QueueMode::OneAtATime → 取一条
  │   ├─ Session.append(Message::User(merged_text))
  │   └─ yield AgentEvent::SteerInjected(text)
  ├─ build_request（包含追加的 user message）
  └─ LLM call N+1  ← agent 看到追加需求
```

### 19.5 Interrupt 数据流（in-stream 中断）

```
Turn N:
  ├─ LLM call N (streaming)
  │   ↓ 用户紧急纠正 → interrupt_channel.cancel()
  ├─ stream 中断（partial assistant 保留，interrupted=true）
  ├─ Session.append(partial assistant)
  ├─ Session.append(Message::User(interrupt text))
  ├─ yield AgentEvent::InterruptProcessed(text)
  ├─ build_request
  └─ LLM call N+1
```

### 19.6 FollowUp 数据流（post-run 续跑）

```
agent Done（end_turn + no tool_use + verification pass）
  ↓ ===== POST-RUN =====
  → drain follow_up_queue:
    ├─ 非空 → 注入新 user message → 回到 START（新 run）
    └─ 空 → END
```

### 19.7 `/continue` 预置 slash command（中断恢复 + 异常续跑）

> **设计动机（review 修订）**：这是用户体感最强的强诉求——极端异常或被不小心中断任务后，能一键继续执行。综合三项目调研：metacodes 的 `resumeRun`（注入 tool_result 续跑）最精细，claude-code 的 `continue`（检测 `interrupted_turn` 自动注入 "Continue from where you left off."）最流畅，pi 只重建上下文不自动续跑（体验最差）。alfred 采用**自动续跑**策略，并支持跨进程恢复。

#### 19.7.1 触发场景

| 场景 | 描述 | continue 行为 |
|---|---|---|
| **用户 Ctrl+C 中断** | streaming 中或 tool 执行中被中断 | 检测最后一条 assistant `interrupted=true`，注入续跑指令 |
| **进程崩溃/kill** | 进程异常退出，session 持久化在 disk | 跨进程恢复：加载 session → 检测中断点 → 续跑 |
| **权限询问超时 suspend** | §19.1 权限询问超时后 session 进入 Suspended | 恢复权限询问或注入 Deny 后续跑 |
| **tool 执行中断** | tool 执行中进程退出 | 注入 `ToolResult::Error(interrupted)`，继续 loop |
| **LLM streaming 中断** | streaming 中断，partial assistant 已保存 | 丢弃 partial，注入续跑指令，重新 stream |
| **用户主动暂停** | Ctrl+B 后台/暂停 | 恢复执行 |

#### 19.7.2 continue 命令流程

```
/continue [session_id?]
  │
  ├─ 无 session_id → 使用当前 session（交互模式）或最近 session（headless 模式）
  ├─ 有 session_id → 加载指定 session（跨进程恢复）
  │
  ▼
load_session_for_continue(session_id):
  ├─ 1. 检查 suspend.json 是否存在
  │   ├─ 存在 → 加载 SuspendInfo（§19.1），走 resumeRun 流程（分场景恢复）
  │   └─ 不存在 → 从 SessionStore 加载完整 session
  ├─ 2. 检测中断点（detect_interruption_point）:
  │   ├─ 最后一条 assistant message 的 interrupted == true → InStreamInterrupt
  │   ├─ 最后一条是 tool_use 无对应 tool_result → PendingToolUse
  │   ├─ session 状态 == Suspended → SuspendedResume
  │   └─ session 正常 Done 但 follow_up_queue 非空 → FollowUpResume
  ├─ 3. 事务性加载（借鉴 metacodes 临时 conversation 试加载）:
  │   ├─ 先在临时副本上恢复，验证完整性
  │   └─ 验证通过才提交到运行时 session
  └─ 4. 注入续跑指令:
      ├─ InStreamInterrupt → 丢弃 partial assistant，注入 user message:
      │   "[系统] 之前的执行被中断。请从中断处继续执行任务，不要重复已完成的工作。"
      ├─ PendingToolUse → 注入 ToolResult::Error(interrupted) + user message:
      │   "[系统] 工具执行被中断。请根据中断的工具调用结果继续。"
      ├─ SuspendedResume → 走 §19.1 分场景恢复策略
      └─ FollowUpResume → 正常 FollowUp 流程（§19.6）
  ▼
AgentLoop::run(resumed_session) → 续跑
```

#### 19.7.3 中断检测（detect_interruption_point）

借鉴 claude-code 的 `detectTurnInterruption`（3 态检测），但 alfred 扩展为 4 态：

```rust
pub enum InterruptionPoint {
    /// LLM streaming 中断：最后一条 assistant 有 content 但 interrupted=true
    InStreamInterrupt { partial_text: String, yielded_deltas: usize },
    /// tool_use 已生成但未执行：最后一条 assistant 有 tool_use，无对应 tool_result
    PendingToolUse { tool_call_id: String, tool_name: String },
    /// session 处于 Suspended 状态（suspend.json 存在）
    SuspendedResume { suspend_info: SuspendInfo },
    /// session 正常结束但有 follow_up 队列
    FollowUpResume { pending_followups: Vec<String> },
    /// 无中断，session 正常结束（continue 无效，提示用户）
    NoInterruption,
}

pub fn detect_interruption_point(sess: &Session) -> InterruptionPoint {
    let conv = sess.conversation();
    // 1. 检查 suspend.json
    if let Some(info) = sess.suspend_info() {
        return InterruptionPoint::SuspendedResume { suspend_info: info.clone() };
    }
    // 2. 检查最后一条消息
    let last = conv.messages().last();
    match last {
        // LLM streaming 中断：最后一条是 assistant 且 interrupted=true
        Some(Message { role: Role::Assistant, interrupted: true, .. }) => {
            InterruptionPoint::InStreamInterrupt { partial_text: last.text_content(), yielded_deltas: 0 }
        }
        // tool_use 已生成但未执行：最后一条 assistant 有 tool_use，
        // 且其后没有对应的 tool_result（即下一条不是 user role 的 ToolResult block）
        Some(Message { role: Role::Assistant, content }) if content.has_tool_use() => {
            // 检查是否所有 tool_use 都有对应 tool_result
            let pending = content.tool_uses().iter().find(|tu| {
                !conv.messages().iter().any(|m|
                    m.role == Role::User && m.content.iter().any(|b|
                        matches!(b, ContentBlock::ToolResult { tool_use_id, .. } if tool_use_id == &tu.id)
                    )
                )
            });
            if let Some(tu) = pending {
                return InterruptionPoint::PendingToolUse { tool_call_id: tu.id.clone(), tool_name: tu.name.clone() };
            }
            // 所有 tool_use 都有 result，非中断
        }
        _ => {}
    }
    // 3. 检查 follow_up 队列
    if !sess.follow_up_queue().is_empty() {
        return InterruptionPoint::FollowUpResume { pending_followups: sess.follow_up_queue().clone() };
    }
    InterruptionPoint::NoInterruption
}
```

#### 19.7.4 跨进程恢复

借鉴 metacodes `--resume-response` + claude-code `--resume <id>` + pi `--session <id>`：

```
# CLI 跨进程恢复
alfred --continue                    # 恢复最近 session
alfred --continue <session_id>       # 恢复指定 session
alfred --resume <session_id>         # --continue 的别名（兼容 cc/pi 习惯）

# 交互模式 slash command
/continue                            # 恢复当前 session 的中断
/continue <session_id>               # 切换并恢复指定 session

# SDK
session.continue_execution()         # 续跑当前 session
session_manager.continue_session(id) # 续跑指定 session

# 服务化 API
POST /sessions/:id/continue          # 触发续跑
```

**跨进程恢复的数据完整性**：
- session 持久化（SessionStore）每 turn 自动 checkpoint：assistant message + tool_results 落盘。
- `suspend.json` 额外记录 `partial_state`（§19.1），用于精细恢复。
- 恢复时先在临时副本上验证 conversation 完整性（无悬空 tool_use/tool_result 对），验证通过才提交。

#### 19.7.5 续跑指令模板

续跑指令注入为 user message，让 LLM 理解中断上下文并继续：

```rust
pub fn continue_instruction(point: &InterruptionPoint) -> String {
    match point {
        InterruptionPoint::InStreamInterrupt { .. } => {
            "[系统] 之前的执行被中断。请从中断处继续执行任务，不要重复已完成的工作。\
             如果之前的思路被打断，请重新梳理当前进度后继续。".to_string()
        }
        InterruptionPoint::PendingToolUse { tool_name, .. } => {
            format!(
                "[系统] 工具 `{tool_name}` 的执行被中断，已注入中断结果。\
                 请根据中断结果决定是否重试或调整策略，然后继续执行任务。"
            )
        }
        InterruptionPoint::SuspendedResume { suspend_info } => {
            match &suspend_info.partial_state {
                PartialState::PendingPermission { .. } => {
                    "[系统] 之前的权限询问已超时，默认拒绝。请调整方案继续。".to_string()
                }
                _ => "[系统] 会话从挂起状态恢复，请继续执行任务。".to_string(),
            }
        }
        InterruptionPoint::FollowUpResume { .. } => {
            // FollowUp 不需要额外指令，直接走 §19.6 流程
            String::new()
        }
        InterruptionPoint::NoInterruption => {
            "[系统] 当前会话无中断点，无需 continue。".to_string()
        }
    }
}
```

#### 19.7.6 continue 与 budget 的关系

- continue 触发的新 run **继承** session 级 `task_budget_remaining` 和 `cost_budget_usd`（跨 run 不重置，与 FollowUp 一致，见 §11.2）。
- continue 触发的新 run **重置** `max_iterations` 和 `max_continuations`（单 run 限）。
- continue 不计入 `max_continuations`（那是 max_tokens 触发的续跑，不是中断恢复）。

### 19.8 服务化 API

- `POST /sessions/:id/steer { text, propagate_to_subagent? }`
- `POST /sessions/:id/interrupt { text }`
- `POST /sessions/:id/followup { text }`
- `POST /sessions/:id/nextturn { text }`
- `POST /sessions/:id/continue` → 触发续跑（检测中断点 + 注入续跑指令 + 重启 loop）
- SSE 事件：`steer_injected` / `interrupt_processed` / `followup_started` / `continue_resumed { interruption_point }`

---

## 20. 对象生命周期与内存策略

### 20.1 Rust 所有权模型

| 对象 | 所有权 | 生命周期 | 销毁 |
|---|---|---|---|
| `Session` | `Arc<RwLock<Session>>` in `SessionManager` | 会话级 | `SessionManager::delete` → `Drop` |
| `Conversation` | `&mut` in `Session` | 会话级，跨轮持久 | `Session::Drop` |
| `Message` | `Vec<Message>` in `Conversation` | 跨轮持久（投影 compact 不删） | `Conversation::Drop` |
| `ToolCall` | turn 作用域，arena 分配 | 单 turn | arena drop |
| `ToolResult` | `Vec<ContentBlock>` in `Message` | 跨轮（compact 原地替换） | `Message::Drop` |
| `ProviderStream` | `Pin<Box<dyn Stream>>` | 单次调用 | stream drop |
| `Capabilities` | `Arc` 共享，`Clone` 轻量 | 会话级 | 引用计数归零 |
| `AgentEvent` | yield 后所有权转移 | 单事件 | 消费者 drop |

### 20.2 内存优化

| 策略 | 做法 | 借鉴 |
|---|---|---|
| arena per-turn | `bumpalo` arena，turn 结束整体释放 | metacodes |
| 投影式 compact | compact 不删原始，boundary 推进 | metacodes |
| 大结果落盘 | 超 `MAX_TOOL_RESULT_BYTES` → 落盘 → 摘要+引用 | cc |
| `Cow<str>` | 消息文本共享不可变片段 | Rust |
| 流式只读工具并发 | stream 中即执行只读工具 | cc |
| 对象池 | `AgentEvent`/`ToolResult` 池化 | — |
| LRU session | 冷会话落盘 | — |
| secureFree | api_key drop 时 zero 化 | metacodes |
| 零全局状态 | 无 `lazy_static`，全注入式 | — |

### 20.3 数据流时序（单轮完整）

```
turn_begin
  ├─ check_abort / check_budget / check_background
  ├─ [INTER-TURN GAP] drain steer_queue → inject user message
  │   → yield AgentEvent::SteerInjected (if any)
  ├─ drain next_turn_queue
  ├─ runAutoCompactIfNeeded（pre-sampling）
  ├─ build_request:
  │   load_project_memory → kg_scoped_recall → task_frontier
  │   → build system_prompt（registry：static cache + dynamic）
  │   → Conversation.render_for_provider() → ProviderRequest
  ├─ provider.stream(req) → StreamChunk*     [IN-STREAM]
  │   ├─ text delta → yield MessageDelta
  │   ├─ tool_use complete + read_only + concurrency_safe
  │   │   → ZeroGain → SameToolError → Permission → Hook.before
  │   │   → yield ToolCall → Tool.call(arena) → Hook.after
  │   │   → tool_updates → 收集到 pending（延迟到 inter-turn gap 应用）→ maybePersistLarge → yield ToolResult → Session.append
  │   └─ stream end / interrupt cancel
  │       ├─ interrupt → Session.append(partial, interrupted) → Session.append(user) → continue
  │       └─ stream end → parse stop
  ├─ parse stop:
  │   ├─ end_turn + no tool_use → Hook.on_stop → acceptance? → verify → Done/continue
  │   │   → MemoryExtractor（on_stop hook）
  │   ├─ max_tokens → inject "Continue" → continue
  │   ├─ has_pending_tool_use → [continue 6] 串行非安全工具 → Session.append → apply pending tool_updates → [INTER-TURN GAP] → continue
  │   └─ error → error_recovery（分类降级）→ continue
  ├─ [POST-RUN] drain follow_up_queue → if any → 新 run / else → END
  └─ turn_end（span 平衡）
```

---

## 21. 服务化部署形态

### 21.1 HTTP API

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/sessions` | 创建会话 |
| POST | `/sessions/:id/messages` (SSE) | 发送消息，流式响应 |
| GET | `/sessions/:id/events` (WS) | 订阅事件流 |
| POST | `/sessions/:id/steer` | 追加需求（排队） |
| POST | `/sessions/:id/interrupt` | 紧急中断 |
| POST | `/sessions/:id/followup` | Done 后续跑 |
| POST | `/sessions/:id/continue` | 中断恢复续跑（§19.7） |
| POST | `/sessions/:id/respond` | 交互面板回执（UiResponse，§6.13） |
| DELETE | `/sessions/:id` | 结束会话 |
| POST | `/goals` | 创建 goal |
| GET | `/goals/:id/events` (SSE) | goal 进度 |
| GET | `/goals/:id/evidence` | 验收证据报告 |
| POST | `/swarms` | 创建 swarm |
| GET | `/health` | 健康检查 |

### 21.2 UI Request 路由

`ServerUiSink` 实现 `UiSink`：
- `emit(event)` → SSE 推送事件（单向，不阻塞）。
- `interact(req)` → SSE 推送 `ui_request` 事件（含 `UiRequest` 序列化）+ `oneshot::channel` 等待 `POST /respond`（含 `UiResponse`），**带超时**。

**交互协议 HTTP schema**：

```
# SSE 推送 ui_request 事件
event: ui_request
data: {
  "request_id": "uuid",
  "panel": "PermissionAsk",            // UiRequest 变体名
  "payload": {                         // UiRequest 变体内容
    "tool_name": "Bash",
    "scope": "Exec",
    "target": "rm -rf /tmp/test",
    "risk_level": "High",
    "options": [...]
  }
}

# POST /respond 回复
POST /sessions/:id/respond
{
  "request_id": "uuid",
  "response": {
    "Permission": {                    // UiResponse 变体名
      "action": "DenyOnce",
      "remember": false
    }
  }
}
```

**超时降级策略**：
- 超时后自动触发 **suspend**（§19.1）：`SuspendInfo` 落盘，session 转入 Suspended 状态，释放运行时资源。
- 权限询问超时 → 默认 `Deny`（fail-safe），session 可后续 resume（§19.7 `/continue`）。
- 验证询问超时 → 默认 `Inconclusive`，agent 继续 loop（不 yield Done）。
- 用户问答超时 → 返回 `Cancelled(Timeout)`，agent 视为无追加输入。
- 计划审批超时 → 返回 `Cancelled(Timeout)` → Reject + suspend。
- 文件编辑超时 → 返回 `Cancelled(Timeout)` + suspend。
- 客户端断连检测：SSE keepalive 心跳 30s，断连等同于超时。

### 21.3 多租户隔离

- 每 `TenantId` 独立 `Quota`（max_sessions / max_tokens_per_min / max_concurrent）。
- `SessionManager` 按 tenant 隔离 `SessionStore` 命名空间。
- `Capabilities` 按 tenant 构造：fs 根目录隔离、shell 环境隔离、permission rules 独立。
- `Provider` 共享连接池，API key 按 tenant 注入。

### 21.4 Transport

SSE / WebSocket / gRPC（prost）三种，统一从 `AgentStream` 转换。

**网络层配置**（服务化部署的网络调优）：
- 服务端 `axum` 监听支持 HTTP/2（h2）和 HTTP/3（h3 over QUIC），客户端优先 h3 连接。
- 非 LLM 网络请求（WebFetch/WebSearch/MCP HTTP）通过 `NetClient`（§3.8），优先 HTTP/3。
- `NetScheduler` 配置可通过 config 调整：`net.max_concurrent` / `net.max_per_host` / `net.max_rps`。
- 多租户场景下，每 tenant 独立 `NetScheduler` 配额，防止单 tenant 耗尽全局网络资源。

---

## 22. 声明式插件包规范

### 22.1 目录结构

```
my-plugin/
├── plugin.toml              # 清单
├── tools/                   # 声明式 tool（JSON schema + cli/mcp/http）
├── commands/                # slash command（prompt 模板 + 可选脚本）
├── skills/                  # skill（SKILL.md + trigger rules）
├── mcp.json                 # MCP server 定义
├── providers/               # 自定义 provider 配置
├── checks/                  # 自定义验收检查
├── hooks/                   # hook 脚本
└── prompts/                 # 自定义 prompt section 覆盖
```

### 22.2 plugin.toml

```toml
[plugin]
name = "my-plugin"
version = "0.1.0"
min_alfred = "0.1.0"

[permissions]
read = ["./data/**"]
exec = ["my_tool_cli"]
net = ["api.example.com"]

[config]
my_setting = { default = "foo", type = "string" }

[[checks.custom]]
name = "my_lint"
command = "my_linter --check"
deterministic = true
```

### 22.3 兼容性

- claude-code commands（`.md`）和 skills（`SKILL.md`）可直接放入；tool 定义轻量转换。
- `alfred extensions import-cc <path>` 命令。

---

## 23. 落地实施路线

### 23.1 当前状态（2026-07-27）

15 crate workspace 全部编译通过，272 测试全绿。核心编排层（AgentLoop 7-continue 状态机、4 fuse、verification gate、compact 投影）已完整实现。剩余工作按 `issues/P-01 ~ P-15` 跟踪，分 6 层推进。

### 23.2 实施分层

| 层 | Issues | 状态 | 说明 |
|---|---|---|---|
| L0 基线 | P-11/P-12/P-15 + presets 移动 + 系统提示词 | ✅ 完成 | GAP 三态修正、presets→root、6 section 注册、P-15 文档对齐（本节） |
| L1 事件溯源 | P-14 | ✅ 完成 | EventSink trait + NoopEventSink（core）+ SqliteEventLog（infra）+ Capabilities.event_sink + agent_loop trace_event |
| L2 tree-sitter | P-01/P-04 | ✅ 完成 | P-01 perception AST/symbols/callgraph 用 tree-sitter-rust ✅；P-04 sandbox 保持正则方案 |
| L3 核心能力 | P-02/P-07/P-13 | ✅ 完成 | P-07 permission bridge 精确匹配 ✅；P-02 SqliteMemoryEngine WAL ✅；P-13 待 P-01（已满足） |
| L4 服务化 | P-03/P-05/P-06/P-09 | ✅ 完成 | P-03 多租户+goal_events broadcast ✅；P-05 refresh_from_provider ✅；P-06 H2 ✅；P-09 LlmJudgeCheck 完整 LLM 调用 ✅ |
| L5 收尾 | P-08/P-10 | ✅ 完成 | P-08 Task→TaskDAG ✅ + P-10 watcher leak 修复 ✅ |

### 23.3 依赖关系

```
L0（无依赖，可并行）
├── L1 P-14 EventSink（无依赖）
├── L2 P-01/P-04 tree-sitter（无依赖）
│   └── L3 P-13 perception 存储分层（依赖 P-01 + P-14）
├── L3 P-02 memory（无依赖）、P-07 swarm（无依赖）
├── L4 P-03/P-05/P-06/P-09（P-09 依赖 P-01）
└── L5 P-08/P-10（无依赖）
```

### 23.4 验收标准

每个 issue 验收见 `issues/P-XX_*.md`。全局验收：
- `cargo build --workspace` 无 error
- `cargo test --workspace` 全绿
- `cargo clippy --workspace` 无 warning（目标）
- GAP_ANALYSIS.md 三态标注与代码一致

---

## 24. 附录：前沿研究引用

**Loop / 完成判定**:
- [SWE-agent ACI](https://arxiv.org/abs/2405.15793) — LM-oriented action/observation interface
- [Cortex Loop](https://cortexloop.org/) — 完成边界确定性检查
- [Harn agent loops](https://harnlang.com/llm/agent_loop.html) — deterministic veto + bounded judge
- [SmartSnap](https://arxiv.org/abs/2512.22322) — proactive evidence seeking
- [Done Is Better than Perfect](https://arxiv.org/abs/2505.19788) — structured multi-turn decomposition
- [Anthropic agent evals](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents) — verifiable end-state

**记忆 / 图记忆**:
- [AriGraph](https://arxiv.org/abs/2407.04363) — episodic + semantic memory graph
- [Task Memory Engine](https://arxiv.org/abs/2505.19436) — task graph DAG
- [Mem0](https://huggingface.co/papers/2504.19413) — production graph memory
- [PlugMem](https://www.microsoft.com/en-us/research/publication/plugmem-a-task-agnostic-plugin-memory-module-for-llm-agents/) — plugin memory module

**Skill 蒸馏**:
- [Agent Skill Induction](https://openreview.net/forum?id=lsAY6fWsog) — unsupervised skill learning
- [AgentDistill](https://huggingface.co/papers/2506.14728) — training-free MCP module distillation
- [AutoSkills](https://openreview.net/forum?id=rJS7Z3Oaw1) — auto skill library from trajectories
- [SkillLens](https://microsoft.github.io/SkillLens/) — experience to skill consumption
- [Anthropic Agent Skills](https://www.anthropic.com/engineering/equipping-agents-for-the-real-world-with-agent-skills) — skill packaging format
- [Metacognitive Learning](https://proceedings.mlr.press/v267/liu25cw.html) — self-improvement needs metacognition

**军团编排**:
- [HALO](https://arxiv.org/abs/2505.13516) — hierarchical orchestration
- [AgentOrchestra](https://huggingface.co/papers/2506.12508) — hierarchical multi-agent
- [SwarmAgentic](https://aclanthology.org/2025.emnlp-main.93.pdf) — automated agentic system generation

**Rust Agent SDK 设计**:
- [Rig](https://www.rig.rs/) — composable trait system
- [AgentSDK](https://www.agentsdk.build/blog/introducing-agents-sdk) — streaming + backpressure
- [ai-agents.rs](https://ai-agents.rs/docs/concepts/) — small capability traits
- [Pragmatic Rust AI Guidelines](https://microsoft.github.io/rust-guidelines/guidelines/ai/index.html) — async at I/O boundaries
- [Agent Safety](https://learn.microsoft.com/en-us/agent-framework/agents/safety) — untrusted tool inputs

**Production Agent**:
- [Production-Grade Agent Skill](https://www.chenli.dev/posts/production_grade_agent_skill_tutorial) — hard gate + artifacts
- [Practical Production Agent Workflows](https://arxiv.org/abs/2512.08769) — design/deploy guidance

---

*本文档为 alfred 评审版最终架构设计，覆盖 16 个维度 + 24 个章节，所有 trait 签名/数据结构/数据流时序/验收边界均已明确，无二义性，可直接按 §23 路线逐层实现。*