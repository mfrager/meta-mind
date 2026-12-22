//! Talk errors.

use thiserror::Error;

use vfs_projection::VfsError;

#[derive(Debug, Error)]
pub enum TalkError {
    #[error("config: {0}")]
    Config(String),
    #[error("rdf: {0}")]
    Rdf(String),
    #[error("vfs: {0}")]
    Vfs(#[from] VfsError),
    #[error("plugin: {0}")]
    Plugin(String),
    #[error("runtime: {0}")]
    Runtime(String),
    #[error("invalid name: {0}")]
    InvalidName(String),
    #[error("data: {0}")]
    Data(String),
    #[error("context: {0}")]
    Context(String),
    #[error("context too large: {0}")]
    ContextTooLarge(String),
    #[error("frame: {0}")]
    Frame(String),
    #[error("task: {0}")]
    Task(String),
    #[error("schedule: {0}")]
    Schedule(String),
    #[error("persistence: {0}")]
    Persistence(String),
    #[error("not found: {0}")]
    NotFound(String),
}

impl From<mm_core::MmError> for TalkError {
    fn from(error: mm_core::MmError) -> Self {
        TalkError::Rdf(error.to_string())
    }
}

impl From<vfs_builder::BuildError> for TalkError {
    fn from(error: vfs_builder::BuildError) -> Self {
        TalkError::Runtime(format!("VFS build failed: {error}"))
    }
}
