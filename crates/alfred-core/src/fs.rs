//! FileSystem trait

use std::path::{Path, PathBuf};

use async_trait::async_trait;

/// 文件系统 trait（抽象 IO 层，支持 sandbox 拦截）
#[async_trait]
pub trait FileSystem: Send + Sync {
    async fn read(&self, path: &Path) -> Result<Vec<u8>, FsError>;
    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), FsError>;
    async fn list(&self, dir: &Path, pattern: &str) -> Result<Vec<PathBuf>, FsError>;
    async fn exists(&self, path: &Path) -> bool;
    async fn metadata(&self, path: &Path) -> Result<FileMetadata, FsError>;
}

/// 文件元数据
#[derive(Debug, Clone)]
pub struct FileMetadata {
    pub size: u64,
    pub is_dir: bool,
    pub is_read_only: bool,
    pub modified: Option<chrono::DateTime<chrono::Utc>>,
}

/// 文件系统错误
#[derive(Debug, Clone, thiserror::Error)]
pub enum FsError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("io error: {0}")]
    Io(String),
}