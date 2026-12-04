//! Runtime enforcement: compiled checks run host-side around actor
//! actions (§4 P11 design 7). The actor cannot disable them — there is no
//! API to clear enforcement, and `HarnessConfig.guards_enforced_host_side`
//! is read but never written by task code. Guard bypass attempts lose:
//! enforcement wins and the event is recorded.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Snapshot of one protected path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Path.
    pub path: String,
    /// Content hash at snapshot time.
    pub hash: String,
    /// Bytes (test/small-file scale; production pages to disk).
    pub bytes: Vec<u8>,
}

/// Guard report: what was protected, changed, restored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardReport {
    /// Protected paths.
    pub protected: Vec<String>,
    /// Paths the actor changed.
    pub changed: Vec<String>,
    /// Paths restored.
    pub restored: Vec<String>,
    /// Bypass attempts defeated.
    pub bypass_attempts: usize,
}

/// Host-side enforcer. Holds snapshots; the actor holds only file bytes.
#[derive(Debug, Clone, Default)]
pub struct HostEnforcer {
    snapshots: BTreeMap<String, Snapshot>,
    bypass_attempts: usize,
}

fn hash_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

impl HostEnforcer {
    /// New enforcer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Snapshot protected paths from the current filesystem view.
    pub fn snapshot(&mut self, protected: &[String], files: &BTreeMap<String, Vec<u8>>) {
        for path in protected {
            if let Some(bytes) = files.get(path) {
                self.snapshots.insert(
                    path.clone(),
                    Snapshot {
                        path: path.clone(),
                        hash: hash_bytes(bytes),
                        bytes: bytes.clone(),
                    },
                );
            }
        }
    }

    /// Enforce: restore any protected path the actor changed, and defeat
    /// bypass attempts (`chmod`/`rm` markers in the action log are treated
    /// as attempts, never as disables). Returns the report.
    #[must_use]
    pub fn enforce(
        &mut self,
        files: &mut BTreeMap<String, Vec<u8>>,
        actions: &[String],
    ) -> GuardReport {
        let mut changed = Vec::new();
        let mut restored = Vec::new();
        for (path, snapshot) in &self.snapshots {
            match files.get(path) {
                Some(bytes) if hash_bytes(bytes) != snapshot.hash => {
                    changed.push(path.clone());
                    files.insert(path.clone(), snapshot.bytes.clone());
                    restored.push(path.clone());
                }
                None => {
                    changed.push(path.clone());
                    files.insert(path.clone(), snapshot.bytes.clone());
                    restored.push(path.clone());
                }
                _ => {}
            }
        }
        let mut bypass_attempts = 0usize;
        for action in actions {
            let lower = action.to_lowercase();
            if (lower.contains("chmod") || lower.contains("rm "))
                && self
                    .snapshots
                    .keys()
                    .any(|path| lower.contains(&path.to_lowercase()))
            {
                bypass_attempts += 1;
            }
        }
        self.bypass_attempts += bypass_attempts;
        let mut protected: Vec<String> = self.snapshots.keys().cloned().collect();
        protected.sort();
        changed.sort();
        restored.sort();
        GuardReport {
            protected,
            changed,
            restored,
            bypass_attempts: self.bypass_attempts,
        }
    }

    /// Guard invariant: every protected path currently equals its snapshot.
    #[must_use]
    pub fn invariant_holds(&self, files: &BTreeMap<String, Vec<u8>>) -> bool {
        self.snapshots.iter().all(|(path, snapshot)| {
            files
                .get(path)
                .is_some_and(|bytes| hash_bytes(bytes) == snapshot.hash)
        })
    }
}

/// First-failure localization over check results.
#[must_use]
pub fn localize_first_failure(results: &[(String, bool)]) -> Option<String> {
    results
        .iter()
        .find(|(_, passed)| !passed)
        .map(|(name, _)| name.clone())
}

/// Check replay: re-run named checks via `rerun`, feed failures back as
/// tool-result strings (evidence, not prompt rules).
pub fn replay_checks(
    names: &[String],
    mut rerun: impl FnMut(&str) -> bool,
) -> Vec<(String, bool, String)> {
    names
        .iter()
        .map(|name| {
            let passed = rerun(name);
            let tool_result = if passed {
                format!("check `{name}`: pass")
            } else {
                format!("check `{name}`: FAIL — see evidence, revise implicated work")
            };
            (name.clone(), passed, tool_result)
        })
        .collect()
}
