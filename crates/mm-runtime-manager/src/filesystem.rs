//! `RuntimeFilesystem`: the only path a backend has into storage (§14.9).

/// Storage failures surfaced through the filesystem boundary.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FilesystemError {
    /// Path escapes the workspace root or hits a rejected symlink.
    #[error("path escapes workspace: {0}")]
    Escape(String),
    /// Path not found.
    #[error("not found: {0}")]
    NotFound(String),
    /// Quota or byte cap exceeded.
    #[error("quota exceeded: {0}")]
    Quota(String),
    /// Underlying I/O failure.
    #[error("io: {0}")]
    Io(String),
}

/// One directory entry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FilesystemEntry {
    /// Workspace-relative path.
    pub path: String,
    /// True for directories.
    pub is_dir: bool,
    /// Byte size (0 for directories).
    pub size: u64,
}

/// Metadata for one path.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FilesystemMetadata {
    /// Byte size.
    pub size: u64,
    /// True for directories.
    pub is_dir: bool,
}

/// Staged-workspace file access behind `RuntimeFilesystem` (P1 ships
/// approach B; §14.7). Sync-back rules live with the implementation.
#[async_trait::async_trait]
pub trait RuntimeFilesystem: Send + Sync + std::fmt::Debug {
    /// Read one workspace-relative path.
    async fn read(&self, path: &str) -> Result<Vec<u8>, FilesystemError>;
    /// Write one workspace-relative path.
    async fn write(&self, path: &str, data: &[u8]) -> Result<(), FilesystemError>;
    /// Check existence.
    async fn exists(&self, path: &str) -> Result<bool, FilesystemError>;
    /// List one directory (non-recursive, workspace-relative).
    async fn list(&self, path: &str) -> Result<Vec<FilesystemEntry>, FilesystemError>;
    /// Stat one path.
    async fn metadata(&self, path: &str) -> Result<FilesystemMetadata, FilesystemError>;
    /// Remove one path.
    async fn remove(&self, path: &str) -> Result<(), FilesystemError>;
    /// Rename within the workspace.
    async fn rename(&self, from: &str, to: &str) -> Result<(), FilesystemError>;
}
