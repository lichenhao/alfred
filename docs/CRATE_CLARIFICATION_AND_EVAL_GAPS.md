# alfred Crate 拆分澄清 + 评测体系差距分析

## 一、Crate 拆分逻辑澄清

当前 16 个 crate（15 生产 + 1 测试），按依赖铁律分层：

```
alfred-proto (纯类型，零依赖)
  ↑
alfred-config (配置引擎，只依赖 proto)
  ↑
alfred-core (trait 体系 + AgentLoop 状态机，零 IO)
  ↑
├── alfred-permission (权限引擎)
├── alfred-sandbox (沙箱引擎)
├── alfred-memory (记忆 + KG + DAG)
├── alfred-perception (AST/符号/依赖图)
├── alfred-verification (完成判定)
│     ↑
├── alfred-infra (Provider/SessionStore/EventLog/NetClient)
│     ↑
├── alfred-tools (内置工具集，依赖上述全部)
│     ↑
├── alfred-extensions (插件加载器)
├── alfred-swarm (军团编排)
│     ↑
├── alfred-server (HTTP/SSE/多租户)
├── alfred-cli (命令行)
└── alfred-sdk (facade re-export)
```

### 拆分逻辑

| crate | 为什么独立 | 合理/可合并 |
|---|---|---|
| `alfred-proto` | 纯类型定义，零逻辑零 IO，所有 crate 共享 | **合理** — 序列化边界清晰 |
| `alfred-config` | 6 层配置合并 + 迁移 + 热重载，独立逻辑域 | **合理** — 配置是横切关注点 |
| `alfred-core` | trait 定义 + AgentLoop 状态机，**零 IO 实现** | **合理** — 这是 SDK 的核心价值，必须可独立编译 |
| `alfred-permission` | deny-first 规则引擎 + protected paths | **可合并到 core** — 但 core 不能有 IO，而 permission 需要文件系统检查 |
| `alfred-sandbox` | 文件/命令/网络沙箱 + dangerousPatterns | **合理** — 独立安全边界 |
| `alfred-memory` | 三通道记忆 + KG + TaskDAG | **合理** — 复杂子系统 |
| `alfred-perception` | tree-sitter AST + 依赖图 + 调用图 | **合理** — 重依赖 tree-sitter，隔离编译时间 |
| `alfred-verification` | 完成判定引擎 | **可合并到 core** — 但有 LLM judge 逻辑 |
| `alfred-infra` | Provider client + SessionStore + EventLog | **合理** — IO 实现层 |
| `alfred-tools` | 内置工具（Read/Write/Edit/Bash/Grep/...） | **合理** — 依赖全部下层 |
| `alfred-extensions` | 插件包加载器 | **合理** — 独立扩展点 |
| `alfred-swarm` | GoalCommander/Officer/Soldier + Battlefield | **合理** — 独立编排层 |
| `alfred-server` | HTTP/SSE + 多租户 session | **合理** — 服务化层 |
| `alfred-cli` | CLI 入口 | **合理** — 二进制入口 |
| `alfred-sdk` | facade re-export + AlfredBuilder | **合理** — 嵌入式入口 |

### 可能过度细分的点

1. **`alfred-permission` + `alfred-sandbox`**：两者都是安全边界，permission 做决策（allow/deny），sandbox 做执行（validate_path/command/network）。可以合并为 `alfred-security`，但当前分离使得 permission 无 IO 依赖、sandbox 有 tree-sitter 依赖，编译隔离有意义。

2. **`alfred-verification`**：功能较薄（DefaultVerificationEngine + 几个 check），理论上可以并入 core。但 ARCHITECTURE 设计中 verification 有 LLM judge + VerificationAgent（子 agent），未来会变复杂，独立有前瞻性。

3. **`alfred-extensions`**：当前功能较薄（manifest 解析 + import-cc），但插件系统是独立扩展点，保持独立合理。

**结论**：拆分逻辑总体合理，遵循"core 零 IO + 每层只依赖下层"的铁律。permission/sandbox/verification 理论上可合并，但当前的分离有编译隔离和职责清晰的实际收益。

---

## 二、评测体系的真实差距

### 当前评测覆盖（不充分）

| 维度 | 当前状态 | 问题 |
|---|---|---|
| 文件操作/代码理解/搜索/Bash | ✅ 12 项黑盒测试 | 通过 CLI 子进程，但只验证文件+stdout |
| **多 session 并发** | ❌ 缺失 | 没有测试同时创建多个 session 并发执行 |
| **SSE 事件时序** | ❌ 缺失 | 没有验证 SSE 事件的顺序和格式 |
| **WS 通信** | ❌ 缺失 | 项目无 WebSocket 实现 |
| **工具调用覆盖率** | ❌ 缺失 | 没有统计哪些工具被调用、哪些没有 |
| **RT（响应时间）** | ❌ 缺失 | 没有测量端到端延迟 |
| **Token 使用** | ❌ 缺失 | 没有从事件中提取 Usage 统计 |
| **Cache 命中** | ❌ 缺失 | 没有验证 prompt cache 命中率 |
| **Subagent 能力** | ❌ 缺失 | AgentTool 未接线，无真实子 agent spawn |
| **Swarm 群 agent** | ❌ 缺失 | GoalCommander 只用 BaseAgent（fs.write 占位），无真实 LLM |
| **共享记忆/图存储** | ❌ 缺失 | SharedBattlefield 有实现但无真实多 agent 协同验证 |
| **事件格式证明** | ❌ 缺失 | 没有输出 SSE 事件的完整 JSON 格式证据 |

### 需要补充的评测

1. **服务器多 session 时序评测**：启动真实 HTTP server → 创建多个 session → 并发发消息 → 捕获 SSE 事件流 → 验证事件顺序和格式
2. **工具调用覆盖率统计**：在评测中记录所有被调用的工具名，输出覆盖率矩阵
3. **RT + Token 统计**：从 AgentEvent::Usage 提取 token 用量，测量端到端 RT
4. **Swarm 协同评测**：创建 GoalCommander + 多 Officer → 执行真实任务 → 验证 SharedBattlefield 消息/产物/事件
5. **Subagent 评测**：AgentTool 接线后，验证子 agent spawn + 上下文裁剪 + 结果回收

---

## 三、云 Agent 产品定位的差距

### 当前状态 vs 预期

| 能力 | 预期 | 当前状态 | 差距 |
|---|---|---|---|
| Web 服务 | HTTP/SSE server | ✅ axum router 实现 | 可用但未验证多 session 并发 |
| 多 session | 并发隔离 | ✅ SessionManager + tenant 隔离 | 缺真实并发证据 |
| Subagent | AgentTool spawn 子 agent | ❌ `new()` 无 deps，降级为文本 | AgentTool 需接线到真实 AgentLoop |
| Swarm 群 agent | GoalCommander + 多 Officer 协同 | ⚠️ 结构存在但 BaseAgent.run() 只用 fs.write | 需让 BaseAgent 持有 Provider+Tools |
| 共享记忆 | SharedBattlefield + KG | ⚠️ Battlefield 实现，但 agent 不真正读写 KG | 需让 agent 在 run() 中调用 memory |
| 图存储 | KG 实体-关系 + hnswlib | ⚠️ SQLite KG，无 hnswlib 向量 | 向量搜索未实现 |
| 工作留痕 | EventLog + TraceEvent | ✅ SqliteEventLog 实现 | 缺评测证据输出 |
| SSE 事件格式 | JSON 格式证明 | ✅ router.rs sse_event() | 缺评测证据输出 |