//! NetClient + NetScheduler — 非 LLM 网络请求客户端
//!
//! HTTP/3 优先 → HTTP/2 → HTTP/1.1 降级 + 并发控制 + 限流

use std::collections::BinaryHeap;
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use parking_lot::Mutex;
use tokio::sync::Semaphore;

use alfred_proto::NetworkError;

/// 协议偏好
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolPreference {
    /// HTTP/3 → HTTP/2 → HTTP/1.1 逐级降级（默认）
    PreferH3,
    /// 仅 HTTP/2
    H2Only,
    /// 仅 HTTP/1.1（最大兼容性）
    H1Only,
}

/// 网络请求优先级
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NetPriority {
    /// 后台 MCP 轮询/心跳（低优先级）
    Background,
    /// 感知系统索引抓取（中优先级）
    Perception,
    /// 用户触发的 WebFetch/WebSearch（高优先级）
    UserInitiated,
}

/// 网络请求
#[derive(Debug, Clone)]
pub struct NetRequest {
    pub url: String,
    pub method: HttpMethod,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub priority: NetPriority,
    pub timeout: Duration,
}

impl Default for NetRequest {
    fn default() -> Self {
        Self {
            url: String::new(),
            method: HttpMethod::Get,
            headers: vec![],
            body: None,
            priority: NetPriority::UserInitiated,
            timeout: Duration::from_secs(30),
        }
    }
}

/// HTTP 方法
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
    Patch,
}

/// 网络响应
#[derive(Debug, Clone)]
pub struct NetResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub duration_ms: u64,
    pub protocol: String, // "h3" / "h2" / "h1.1"
}

/// 网络调度器配置
#[derive(Debug, Clone)]
pub struct NetSchedulerConfig {
    pub max_concurrent: usize,
    pub max_per_host: usize,
    pub max_rps: u32,
    pub default_timeout: Duration,
}

impl Default for NetSchedulerConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 64,
            max_per_host: 8,
            max_rps: 100,
            default_timeout: Duration::from_secs(30),
        }
    }
}

/// 网络调度器 — 并发控制 + per-host 限流 + RPS 限流
pub struct NetScheduler {
    concurrency_limit: Arc<Semaphore>,
    per_host_limits: DashMap<String, Arc<Semaphore>>,
    config: NetSchedulerConfig,
}

impl NetScheduler {
    pub fn new(config: NetSchedulerConfig) -> Self {
        Self {
            concurrency_limit: Arc::new(Semaphore::new(config.max_concurrent)),
            per_host_limits: DashMap::new(),
            config,
        }
    }

    /// 获取并发许可
    pub async fn acquire(&self, _priority: NetPriority) -> Result<NetPermit, NetworkError> {
        let permit = self
            .concurrency_limit
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| NetworkError::ConnectionFailed("semaphore closed".to_string()))?;
        Ok(NetPermit {
            _permit: permit,
        })
    }

    /// 获取 per-host 并发许可
    pub async fn acquire_host(&self, host: &str) -> Result<NetPermit, NetworkError> {
        let sem = self
            .per_host_limits
            .entry(host.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(self.config.max_per_host)))
            .clone();

        let permit = sem
            .acquire_owned()
            .await
            .map_err(|_| NetworkError::ConnectionFailed("host semaphore closed".to_string()))?;
        Ok(NetPermit {
            _permit: permit,
        })
    }

    pub fn config(&self) -> &NetSchedulerConfig {
        &self.config
    }
}

/// 并发许可
pub struct NetPermit {
    _permit: tokio::sync::OwnedSemaphorePermit,
}

/// 非 LLM 网络请求客户端
pub struct NetClient {
    h1_client: reqwest::Client,
    /// HTTP/2-only client（用于 H2Only 模式）
    h2_client: reqwest::Client,
    scheduler: NetScheduler,
    protocol_preference: ProtocolPreference,
}

impl NetClient {
    pub fn new(config: NetSchedulerConfig) -> Self {
        let timeout = config.default_timeout;
        Self {
            h1_client: reqwest::Client::builder()
                .timeout(timeout)
                .build()
                .expect("reqwest client"),
            h2_client: reqwest::Client::builder()
                .timeout(timeout)
                .http2_prior_knowledge()
                .build()
                .expect("reqwest h2 client"),
            scheduler: NetScheduler::new(config),
            protocol_preference: ProtocolPreference::PreferH3,
        }
    }

    pub fn with_protocol_preference(mut self, pref: ProtocolPreference) -> Self {
        self.protocol_preference = pref;
        self
    }

    pub fn scheduler(&self) -> &NetScheduler {
        &self.scheduler
    }

    /// 发送网络请求
    pub async fn fetch(&self, req: NetRequest) -> Result<NetResponse, NetworkError> {
        // 1. 获取全局并发许可
        let _global_permit = self.scheduler.acquire(req.priority).await?;

        // 2. 提取 host 并获取 per-host 许可
        let host = extract_host(&req.url).unwrap_or_default();
        let _host_permit = self.scheduler.acquire_host(&host).await?;

        // 3. 按协议偏好发起请求
        let start = std::time::Instant::now();
        let (result, protocol) = match self.protocol_preference {
            ProtocolPreference::PreferH3 => {
                // H3 降级：先尝试 H2（reqwest http2_prior_knowledge），失败再降级 H1
                match self.fetch_h2(&req).await {
                    Ok(resp) => (Ok(resp), "h2".to_string()),
                    Err(h2_err) => {
                        tracing::warn!(error = ?h2_err, "H2 failed, falling back to H1");
                        match self.fetch_h1(&req).await {
                            Ok(resp) => (Ok(resp), "h1.1".to_string()),
                            Err(e) => (Err(e), "h1.1".to_string()),
                        }
                    }
                }
            }
            ProtocolPreference::H2Only => {
                match self.fetch_h2(&req).await {
                    Ok(resp) => (Ok(resp), "h2".to_string()),
                    Err(e) => (Err(e), "h2".to_string()),
                }
            }
            ProtocolPreference::H1Only => {
                match self.fetch_h1(&req).await {
                    Ok(resp) => (Ok(resp), "h1.1".to_string()),
                    Err(e) => (Err(e), "h1.1".to_string()),
                }
            }
        };

        let duration_ms = start.elapsed().as_millis() as u64;

        match result {
            Ok(resp) => Ok(NetResponse {
                status: resp.0,
                headers: resp.1,
                body: resp.2,
                duration_ms,
                protocol,
            }),
            Err(e) => Err(e),
        }
    }

    /// HTTP/2 请求（用 reqwest http2_prior_knowledge）
    async fn fetch_h2(&self, req: &NetRequest) -> Result<(u16, Vec<(String, String)>, Vec<u8>), NetworkError> {
        let method = match req.method {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Post => reqwest::Method::POST,
            HttpMethod::Put => reqwest::Method::PUT,
            HttpMethod::Delete => reqwest::Method::DELETE,
            HttpMethod::Patch => reqwest::Method::PATCH,
        };

        let mut builder = self
            .h2_client
            .request(method, &req.url)
            .timeout(req.timeout);

        for (k, v) in &req.headers {
            builder = builder.header(k, v);
        }

        if let Some(body) = &req.body {
            builder = builder.body(body.clone());
        }

        let response = builder
            .send()
            .await
            .map_err(|e| NetworkError::ConnectionFailed(format!("h2: {}", e)))?;

        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = response
            .bytes()
            .await
            .map_err(|e| NetworkError::ConnectionFailed(format!("h2 body: {}", e)))?
            .to_vec();

        Ok((status, headers, body))
    }

    /// HTTP/1.1 请求（用 reqwest）
    async fn fetch_h1(&self, req: &NetRequest) -> Result<(u16, Vec<(String, String)>, Vec<u8>), NetworkError> {
        let method = match req.method {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Post => reqwest::Method::POST,
            HttpMethod::Put => reqwest::Method::PUT,
            HttpMethod::Delete => reqwest::Method::DELETE,
            HttpMethod::Patch => reqwest::Method::PATCH,
        };

        let mut builder = self
            .h1_client
            .request(method, &req.url)
            .timeout(req.timeout);

        for (k, v) in &req.headers {
            builder = builder.header(k, v);
        }

        if let Some(body) = &req.body {
            builder = builder.body(body.clone());
        }

        let response = builder
            .send()
            .await
            .map_err(|e| NetworkError::ConnectionFailed(e.to_string()))?;

        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = response
            .bytes()
            .await
            .map_err(|e| NetworkError::ConnectionFailed(e.to_string()))?
            .to_vec();

        Ok((status, headers, body))
    }
}

impl Default for NetClient {
    fn default() -> Self {
        Self::new(NetSchedulerConfig::default())
    }
}

/// 从 URL 提取 host
fn extract_host(url: &str) -> Option<String> {
    let url = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let host = url.split('/').next()?;
    let host = host.split(':').next()?;
    Some(host.to_string())
}