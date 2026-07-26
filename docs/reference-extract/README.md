# 参考项目经验提取索引

> **用途**: alfred 项目实现级参照，编码时直接查阅，持续学习与二次蒸馏
> **更新规则**: 每次从参考项目提取新经验时更新此索引 + 对应 extract 文件

---

## 文件清单

| 文件 | 来源项目 | 语言 | 提取日期 |
|---|---|---|---|
| [metacodes-extract.md](./metacodes-extract.md) | `cc-t2z/metacodes` | Zig | 2026-07-26 |
| [claude-code-extract.md](./claude-code-extract.md) | `claude-code-main/src` | TypeScript | 2026-07-26 |
| [pi-extract.md](./pi-extract.md) | `pi` | TypeScript | 2026-07-26 |

---

## 按主题快速定位

### Loop / 状态机 / 熔断

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| 7 continue 点实现 | §5 精确代码 | §7 continue 表 | §6 stop_reason 分流 |
| ZeroGainTracker | §1 hash 去误杀 | — | — |
| SameToolErrorTracker | §1 正交设计 | — | — |
| stop_reason 不信任 | §5 switch 逻辑 | — | §6 aborted 跳过 |
| 四层熔断顺序 | §5 优先级 | — | — |

### Compact / 上下文管理

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| 五级降级 | §4 阈值+算法 | §3 阈值公式 | — |
| 9 段摘要 prompt | §4 完整 prompt | §3 NO_TOOLS_PREAMBLE | — |
| 投影式 compact | §4 boundary 推进 | — | — |
| 任务锚 | §4 硬追加保底 | — | — |
| model_switch_compact | §3 旧模型 compact | — | — |
| 5% 最小收益 | §4 防无效压缩 | — | — |
| preview-then-commit | §4 防并发 | — | — |
| cache break 检测 | §7 击穿告警 | §2 5%+2000 双阈值 | — |

### Model / Provider

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| per-model thinking | — | — | §1 7级+10格式+clamp |
| model 解析优先级 | — | — | §3 5层链 |
| model_switch_compact | §3 完整策略 | — | — |
| fallback model | — | §7 529×3 | — |
| streaming→non-streaming | — | §7 降级+discard | — |

### Tool / 工具系统

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| input_schema 格式 | §8 PropSpec | §6 JSON Schema | — |
| isConcurrencySafe | — | §1 双字段+动态判定 | — |
| 流式并发执行 | — | §1 StreamingToolExecutor | — |
| addedToolNames | — | — | §7 splitDeferredTools |
| 大结果落盘 | — | §6 400KB+200KB | — |
| deferred 工具 | §8 deferred 标记 | — | §7 三 provider 加载 |

### Permission / 安全

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| fail-safe deny | §6 非交互 deny | — | — |
| always_allow 持久化 | §6 settings.local.json | — | — |
| permission 选项 | §6 4 选项 | §8 bash/file 选项 | — |
| 规则匹配语法 | §6 ToolName(pattern) | — | — |

### UI / 交互

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| UiRequest union | §7 4 变体 | — | — |
| AskUserQuestion | — | §8 完整 schema | — |
| ExtensionUIContext | — | — | §5 14 方法 |
| RPC JSONL 协议 | — | — | §5 完整协议 |
| Permission dialog | — | §8 bash/file 选项 | — |

### Session / 恢复

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| suspend.json schema | §2 完整结构 | — | — |
| resumeRun | §2 分场景恢复 | — | — |
| SessionTree | — | — | §4 parentId 树 |
| fork | — | — | §4 整文件拷贝 |
| aborted 消息处理 | — | — | §6 跳过逻辑 |

### Prompt / 缓存

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| section 列表 | §7 顺序+内容 | §5 完整文本 | — |
| cache_control | §7 ephemeral+位置 | §2 标记策略 | — |
| boundary 哨兵 | — | §2 哨兵分割 | — |
| section 缓存 | — | §2 cached vs uncached | — |

### Error / 重试

| 主题 | metacodes | claude-code | pi |
|---|---|---|---|
| 指数退避 | — | §7 base=500/cap=32/jitter=25% | — |
| 529 fallback | — | §7 3次后切换 | — |
| streaming 降级 | — | §7 discard 机制 | — |
| stop_reason 分流 | — | — | §6 aborted/length/error |
| withhold 机制 | — | §7 先恢复后泄漏 | — |

---

## 二次蒸馏指南

### 何时更新此目录

1. **编码过程中发现新经验**：在对应 extract 文件追加章节 + 更新此索引
2. **参考项目更新**：重新调研变化部分，更新 extract 文件
3. **新参考项目加入**：创建新 extract 文件 + 更新此索引

### 蒸馏流程

```
参考项目代码 → explorer 调研 → extract 文件（精确代码+数据结构+阈值）
                                    ↓
                            alfred 编码时直接参照
                                    ↓
                            编码中发现差异 → 更新 extract
                                    ↓
                            alfred 实现完成 → 反向提取 alfred 自身经验
```

### alfred 自身经验（待积累）

编码完成后，在此追加 alfred 独有的设计经验（如 HTTP/3 降级、NetScheduler 防风暴、ModelRouter 复杂度路由等），供后续项目参考。