//! Runtime plane for P12 (§14.17): runtime pins + environment lock
//! recorded for reproducible evaluation; session restore drill.
//!
//! A `RuntimePin` names the exact backend versions an evaluation ran with.
//! The environment lock records the workspace + graph state hash. Restore
//! with a fresh interpreter reproduces the same artifacts because durable
//! state is files and artifacts, never interpreter memory (O17).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Pinned backend versions for one evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimePin {
    /// Language → backend implementation + version.
    pub backends: BTreeMap<String, String>,
    /// Shell adapter version.
    pub shell: String,
    /// Frame registry version.
    pub registry: String,
}

/// Environment lock: hashes of workspace files + graph state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentLock {
    /// Pinned runtimes.
    pub pins: RuntimePin,
    /// Content hash of the workspace snapshot.
    pub workspace_hash: String,
    /// Content hash of the graph state.
    pub graph_hash: String,
}

fn hash_map(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hasher = Sha256::new();
    let mut keys: Vec<&String> = files.keys().collect();
    keys.sort();
    for key in keys {
        hasher.update(key.as_bytes());
        hasher.update([0]);
        hasher.update(&files[key]);
        hasher.update([1]);
    }
    format!("{:x}", hasher.finalize())
}

/// Lock the environment: hash workspace files + graph export.
#[must_use]
pub fn lock_environment(
    pins: RuntimePin,
    workspace: &BTreeMap<String, Vec<u8>>,
    graph_state: &str,
) -> EnvironmentLock {
    let mut hasher = Sha256::new();
    hasher.update(graph_state.as_bytes());
    EnvironmentLock {
        pins,
        workspace_hash: hash_map(workspace),
        graph_hash: format!("{:x}", hasher.finalize()),
    }
}

/// Restore drill: given the lock and a fresh file view, assert the view
/// reproduces the locked workspace hash. Interpreter memory plays no role.
#[must_use]
pub fn restore_matches(lock: &EnvironmentLock, fresh_view: &BTreeMap<String, Vec<u8>>) -> bool {
    hash_map(fresh_view) == lock.workspace_hash
}
