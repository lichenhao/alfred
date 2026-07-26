# Pre-Implementation Verification Spikes — Results

> 执行日期：2026-07-26
> 执行环境：Rust 1.97.1 (stable-x86_64-pc-windows-msvc), Windows 11, VS Build Tools 2022

## Spike 1: async fn in trait Send 约束方案 ✅ PASS

**结论：alfred core trait 必须用 `async-trait` 宏。**

验证了 5 种方案：

| 方案 | 编译 | 运行 | `Arc<dyn Trait>` | `tokio::spawn` | 适用场景 |
|------|------|------|-------------------|----------------|----------|
| A. `async-trait` 宏 | ✅ | ✅ | ✅ | ✅ | **alfred core trait（动态分发必需）** |
| B. `trait_variant::make(Send)` | ✅ | ✅ | ❌ | ✅（静态分发） | 静态分发的内部 trait |
| C. 原生 `impl Future + Send` | ✅ | ✅ | ❌ | ✅（静态分发） | 静态分发的内部 trait |
| D. `async-trait` + `Arc<dyn>` + `tokio::spawn` | ✅ | ✅ | ✅ | ✅ | **alfred Capabilities 模式** |
| E. `trait_variant` + `Arc<dyn>` | ❌ | — | — | — | **不可行** |

**关键发现**：`trait_variant::make(Send)` 生成的 trait 包含 `impl Trait` 返回类型，**不是 dyn compatible**。这意味着 alfred 设计中所有需要 `Arc<dyn Trait>` 动态分发的能力 trait（Provider, MemoryEngine, PerceptionEngine, VerificationEngine, SandboxEngine, ToolRegistry 等）**必须用 `async-trait` 宏**。

`trait_variant` 可用于不需要动态分发的内部 trait（如静态分发的中间层）。

### 对设计文档的影响

- `ARCHITECTURE.md` §6 中的所有 core trait 定义应使用 `#[async_trait]` 宏
- `TECHNICAL_DESIGN.md` 的依赖清单中 `async-trait = "0.1"` 和 `trait-variant = "0.1"` 都保留，但用途区分明确

## Spike 2: h3 + 网络依赖编译验证 ✅ PASS

**结论：需要修正 3 个 crate 名/版本号。**

### 修正项

| 设计文档原值 | 正确值 | 原因 |
|--------------|--------|------|
| `governator = "0.4"` | `governor = "0.10"` | crate 名错误（`governator` 不存在） |
| — | `tower_governor = "0.8"` | 新增 tower 中间件集成 |
| `h3 = "0.0.6"` | `h3 = "0.0.8"` | `h3-quinn 0.0.7` 与 `quinn 0.11` 不兼容（`StreamId` 字段 private） |
| `h3-quinn = "0.0.7"` | `h3-quinn = "0.0.10"` | 修复与 `quinn 0.11` 的兼容性 |

### 验证通过的依赖组合

```toml
reqwest = { version = "0.12", features = ["rustls-tls", "stream"] }
quinn = { version = "0.11", features = ["rustls", "runtime-tokio"] }
h3 = "0.0.8"
h3-quinn = "0.0.10"
hyper = { version = "1", features = ["full"] }
hyper-util = { version = "0.1", features = ["tokio"] }
tower = { version = "0.5", features = ["limit", "timeout", "retry", "buffer"] }
governor = "0.10"
tower_governor = "0.8"
```

**注意**：`h3 0.0.8` 是 MSRV 1.85 兼容的最高版本（`h3 0.0.9+` 可能需要更高 Rust 版本）。Cargo 自动选择 MSRV 兼容版本。

## Spike 3: workspace 骨架编译验证 ✅ PASS

**结论：15 crate workspace 骨架编译通过。**

- 15 个空 crate 全部编译成功（`cargo build --workspace`）
- 依赖拓扑正确：proto ← config ← core ← {permission, sandbox, memory, perception, verification} ← infra ← tools ← ...
- `alfred-core` 零外部 IO 依赖约束已就绪（当前 Cargo.toml 无 IO 依赖）

### 环境前置条件

- **MSVC linker (`link.exe`) 必需**：初始安装的 Rust 工具链缺少 VS Build Tools，导致任何带 C build script 的依赖（proc-macro2, parking_lot 等）编译失败。已通过 `winget install Microsoft.VisualStudio.2022.BuildTools` 安装修复。
- **PATH 配置**：Rust 安装在 `~/.cargo/bin`，需确保 PATH 包含此路径。

## 对 Known Risks 的更新

| 风险 | 原状态 | 验证后状态 |
|------|--------|------------|
| 1. async trait Send 约束 | 未验证 | ✅ 已解决——用 `async-trait` 宏（`trait_variant` 不支持 dyn dispatch） |
| 2. h3 crate 成熟度 | 未验证 | ✅ 已解决——`h3 0.0.8` + `h3-quinn 0.0.10` 编译通过 |
| 3. resolve_model 伪代码 | `/* assessed */` 占位 | ✅ 已修复——用 `ComplexityAssessor` trait 替换 |
| 4. Capabilities 可选能力策略 | 不明确 | ✅ 已解决——Noop 实现策略（非 Option） |
| 5. Subagent file conflict | 未验证 | ⏳ Wave 0 stub lib.rs 已就绪（空文件） |

## 下一步

1. **Wave 0: alfred-proto** — 纯类型定义 + serde+bincode roundtrip 测试
2. 更新 `ARCHITECTURE.md` 标注 async-trait 为 core trait 必选方案
3. 更新 `SWARM_DEV_PLAN.md` Wave 1a 中的 trait 定义说明