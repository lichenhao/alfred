//! Spike: 验证网络依赖编译兼容性（修复版：governor + h3-quinn 0.0.10）

fn main() {
    println!("=== Network Dependencies Compile Check ===");

    // reqwest
    let _ = reqwest::Client::builder().build();
    println!("[PASS] reqwest");

    // quinn
    let _: Option<quinn::Endpoint> = None;
    println!("[PASS] quinn types exist");

    // h3
    let _: Option<h3::client::SendRequest<h3_quinn::OpenStreams, bytes::Bytes>> = None;
    println!("[PASS] h3 + h3-quinn types exist");

    // hyper
    let _: hyper::Uri;
    println!("[PASS] hyper");

    // tower 限流
    let _ = tower::ServiceBuilder::new()
        .layer(tower::limit::ConcurrencyLimitLayer::new(64));
    println!("[PASS] tower ConcurrencyLimitLayer");

    // governor 速率限制
    let _ = governor::RateLimiter::direct(governor::Quota::per_second(std::num::NonZeroU32::new(100).unwrap()));
    println!("[PASS] governor RateLimiter");

    // tower-governor
    let _ = tower_governor::governor::GovernorConfigBuilder::default();
    println!("[PASS] tower_governor GovernorConfigBuilder");

    println!("\n=== All network deps compile successfully ===");
}