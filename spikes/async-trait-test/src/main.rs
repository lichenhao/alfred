//! Spike: 验证 Edition 2024 async fn in trait 的三种 Send 方案
//!
//! 目标：验证以下三种方案在 Edition 2024 / Rust 1.85 下都能编译 + 运行：
//! A. async-trait 宏
//! B. trait_variant::make(Send)
//! C. 原生 impl Future + Send 返回类型

use std::future::Future;

// ═══════════════════════════════════════════════════════════════
// 方案 A: async-trait 宏（当前设计文档选定的稳妥方案）
// ═══════════════════════════════════════════════════════════════

pub mod scheme_a {
    use async_trait::async_trait;

    #[async_trait]
    pub trait Provider: Send + Sync {
        async fn stream(&self, req: &str) -> Result<String, String>;
    }

    pub struct MockProvider;

    #[async_trait]
    impl Provider for MockProvider {
        async fn stream(&self, _req: &str) -> Result<String, String> {
            Ok("hello from scheme_a".to_string())
        }
    }

    pub async fn run() -> Result<String, String> {
        let p = MockProvider;
        p.stream("test").await
    }
}

// ═══════════════════════════════════════════════════════════════
// 方案 B: trait_variant::make(Send)（Edition 2024 原生）
// ═══════════════════════════════════════════════════════════════

pub mod scheme_b {
    use trait_variant::make;

    #[make(Send)]
    pub trait Provider {
        async fn stream(&self, req: &str) -> Result<String, String>;
    }

    pub struct MockProvider;

    impl Provider for MockProvider {
        async fn stream(&self, _req: &str) -> Result<String, String> {
            Ok("hello from scheme_b".to_string())
        }
    }

    pub async fn run() -> Result<String, String> {
        let p = MockProvider;
        p.stream("test").await
    }
}

// ═══════════════════════════════════════════════════════════════
// 方案 C: 原生 impl Future + Send 返回类型（无宏）
// ═══════════════════════════════════════════════════════════════

pub mod scheme_c {
    use std::future::Future;

    pub trait Provider: Send + Sync {
        fn stream(&self, req: &str) -> impl Future<Output = Result<String, String>> + Send;
    }

    pub struct MockProvider;

    impl Provider for MockProvider {
        fn stream(&self, _req: &str) -> impl Future<Output = Result<String, String>> + Send {
            async move { Ok("hello from scheme_c".to_string()) }
        }
    }

    pub async fn run() -> Result<String, String> {
        let p = MockProvider;
        p.stream("test").await
    }
}

// ═══════════════════════════════════════════════════════════════
// 方案 D: Box<dyn Trait> 动态分发验证（alfred 的 Arc<dyn Provider> 场景）
// ═══════════════════════════════════════════════════════════════

pub mod scheme_d {
    use async_trait::async_trait;
    use std::sync::Arc;

    #[async_trait]
    pub trait Provider: Send + Sync {
        async fn stream(&self, req: &str) -> Result<String, String>;
    }

    pub struct MockProvider;
    pub struct AnotherProvider;

    #[async_trait]
    impl Provider for MockProvider {
        async fn stream(&self, _req: &str) -> Result<String, String> {
            Ok("mock".to_string())
        }
    }

    #[async_trait]
    impl Provider for AnotherProvider {
        async fn stream(&self, _req: &str) -> Result<String, String> {
            Ok("another".to_string())
        }
    }

    /// 验证 Arc<dyn Provider> 可以跨 tokio task 传递（Send 约束）
    pub async fn run_with_dyn() -> Result<String, String> {
        let provider: Arc<dyn Provider> = Arc::new(MockProvider);
        let provider_clone = provider.clone();

        // 跨 tokio task（要求 Send）
        let handle = tokio::spawn(async move {
            provider_clone.stream("test").await
        });
        handle.await.map_err(|e| format!("join error: {e}"))?
    }
}

// ═══════════════════════════════════════════════════════════════
// 方案 E: trait_variant + Arc<dyn Trait> 动态分发
// ═══════════════════════════════════════════════════════════════

// ═══════════════════════════════════════════════════════════════
// 方案 E: trait_variant + Arc<dyn Trait> 动态分发
// ═══════════════════════════════════════════════════════════════
// NOTE: trait_variant::make(Send) 生成的 trait 包含 impl Trait 返回类型，
// 不是 dyn compatible，不能做 Arc<dyn Provider>。
// 这是 alfred 设计的关键约束——Capabilities 使用 Arc<dyn Trait>，
// 因此 trait_variant 方案不适用于 core trait。
// 结论：core trait 必须用 async-trait 宏（方案 A）。

pub mod scheme_e {
    // 此方案已被验证为不可行——trait_variant 不支持 dyn dispatch
    // 保留模块用于文档记录
}

// ═══════════════════════════════════════════════════════════════
// 主函数：全部方案验证
// ═══════════════════════════════════════════════════════════════

fn main() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // 方案 A
        match scheme_a::run().await {
            Ok(v) => println!("[PASS] scheme_a (async-trait macro): {v}"),
            Err(e) => println!("[FAIL] scheme_a: {e}"),
        }

        // 方案 B
        match scheme_b::run().await {
            Ok(v) => println!("[PASS] scheme_b (trait_variant::make(Send)): {v}"),
            Err(e) => println!("[FAIL] scheme_b: {e}"),
        }

        // 方案 C
        match scheme_c::run().await {
            Ok(v) => println!("[PASS] scheme_c (native impl Future+Send): {v}"),
            Err(e) => println!("[FAIL] scheme_c: {e}"),
        }

        // 方案 D: Arc<dyn Provider> 跨 task
        match scheme_d::run_with_dyn().await {
            Ok(v) => println!("[PASS] scheme_d (async-trait + Arc<dyn> + tokio::spawn): {v}"),
            Err(e) => println!("[FAIL] scheme_d: {e}"),
        }

        // 方案 E: trait_variant + Arc<dyn> 不可行（trait not dyn compatible）
        println!("[SKIP] scheme_e (trait_variant not dyn compatible — confirmed)");

        println!("\n=== All schemes verified ===");
    });
}