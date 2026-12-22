//! Temporary RDF and CCR paths with reopen helpers.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tempfile::{Builder, TempDir};

/// A temporary Talk store. Each test owns one directory.
#[derive(Debug, Clone)]
pub struct TempStore {
    dir: Arc<TempDir>,
}

impl TempStore {
    /// Create a fresh store with temporary RDF and CCR paths.
    pub fn new() -> Self {
        Self::with_prefix("talk-testkit-")
    }

    /// Create a fresh store with a custom temp directory prefix.
    pub fn with_prefix(prefix: &str) -> Self {
        let dir = Builder::new()
            .prefix(prefix)
            .tempdir()
            .expect("create temp store");
        Self { dir: Arc::new(dir) }
    }

    /// Root temporary directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    /// RDF graph directory for `[storage].graph_path`.
    #[must_use]
    pub fn graph_path(&self) -> PathBuf {
        self.dir.path().join("graph")
    }

    /// CCR SQLite path for `[context].ccr_path`.
    #[must_use]
    pub fn ccr_path(&self) -> PathBuf {
        self.dir.path().join("context").join("ccr.sqlite")
    }

    /// Generated config path for `talkd --config`.
    #[must_use]
    pub fn config_path(&self) -> PathBuf {
        self.dir.path().join("talk.toml")
    }

    /// Server log path.
    #[must_use]
    pub fn log_path(&self) -> PathBuf {
        self.dir.path().join("talkd.log")
    }

    /// Reopen the same temporary directory without deleting its contents.
    #[must_use]
    pub fn reopen(&self) -> Self {
        Self {
            dir: Arc::clone(&self.dir),
        }
    }

    /// Write a file relative to the store root.
    pub fn write_file(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.dir.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(&path, content).expect("write store file");
        path
    }
}

impl Default for TempStore {
    fn default() -> Self {
        Self::new()
    }
}
