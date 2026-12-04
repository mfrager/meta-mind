//! Snapshot/transaction layer: stage → conflict detect → integrate → test
//! → commit version. Preserved-work diffs come from hash comparison per
//! round: files whose hashes the evidence does not implicate keep their
//! bytes and their hashes (O9).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Snapshot failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SnapshotError {
    /// Filesystem failure.
    #[error("snapshot io: {0}")]
    Io(String),
    /// Conflicting staged edit for the same path.
    #[error("conflict: `{0}` staged twice with different content")]
    Conflict(String),
}

/// Preserved-work accounting for one round.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PreservedWork {
    /// Unchanged files (byte-identical).
    pub preserved: Vec<String>,
    /// Changed files.
    pub revised: Vec<String>,
    /// Ratio `preserved / (preserved + revised)`.
    pub ratio: f64,
}

/// Staged workspace snapshot with conflict detection.
#[derive(Debug)]
pub struct Snapshot {
    /// Snapshot root.
    pub root: PathBuf,
    staged: HashMap<String, String>,
}

impl Snapshot {
    /// Snapshot over `root` (created if missing).
    pub fn new(root: &Path) -> Result<Self, SnapshotError> {
        std::fs::create_dir_all(root).map_err(|error| SnapshotError::Io(error.to_string()))?;
        Ok(Self {
            root: root.to_path_buf(),
            staged: HashMap::new(),
        })
    }

    /// Stage one edit; a second *different* content for the same path is a
    /// conflict (the loser re-plans, P6 failure mode).
    pub fn stage(&mut self, path: &str, content: String) -> Result<(), SnapshotError> {
        if let Some(existing) = self.staged.get(path) {
            if existing != &content {
                return Err(SnapshotError::Conflict(path.into()));
            }
            return Ok(());
        }
        self.staged.insert(path.into(), content);
        Ok(())
    }

    /// Integrate staged edits into the root; returns per-file hashes.
    pub fn integrate(&mut self) -> Result<HashMap<String, String>, SnapshotError> {
        for (path, content) in std::mem::take(&mut self.staged) {
            let full = self.root.join(&path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| SnapshotError::Io(error.to_string()))?;
            }
            std::fs::write(&full, content).map_err(|error| SnapshotError::Io(error.to_string()))?;
        }
        Ok(crate::harness::hash_tree(&self.root))
    }

    /// Preserved-work diff between two hash maps.
    #[must_use]
    pub fn preserved_work(
        before: &HashMap<String, String>,
        after: &HashMap<String, String>,
    ) -> PreservedWork {
        let mut preserved = Vec::new();
        let mut revised = Vec::new();
        let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
        keys.sort();
        keys.dedup();
        for key in keys {
            if before.get(key) == after.get(key) {
                preserved.push(key.clone());
            } else {
                revised.push(key.clone());
            }
        }
        let total = (preserved.len() + revised.len()) as f64;
        PreservedWork {
            ratio: if total == 0.0 {
                1.0
            } else {
                preserved.len() as f64 / total
            },
            preserved,
            revised,
        }
    }
}
