//! `vfs-snapshot` — Phase 7 save and restore (design §4, §10).
//!
//! Saves layers, membership, template versions, bindings,
//! source versions, config, and source revisions.
//! Live bytes stay in backends when revision reads allow it.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use vfs_projection::VfsError;

/// One saved snapshot. Plain data, easy to store as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: String,
    pub version: u64,
    pub layers: Vec<String>,
    pub membership: BTreeMap<String, Vec<String>>,
    pub template_versions: BTreeMap<String, String>,
    pub bindings: BTreeMap<String, String>,
    pub source_versions: BTreeMap<String, String>,
    pub config: BTreeMap<String, String>,
    pub revisions: BTreeMap<String, String>,
}

/// Live view that snapshots describe. Restores swap it back at once.
#[derive(Debug, Clone, Default)]
pub struct LiveView {
    pub layers: Vec<String>,
    pub membership: BTreeMap<String, Vec<String>>,
    pub template_versions: BTreeMap<String, String>,
    pub bindings: BTreeMap<String, String>,
    pub source_versions: BTreeMap<String, String>,
    pub config: BTreeMap<String, String>,
    pub revisions: BTreeMap<String, String>,
    pub version: u64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SnapshotError {
    #[error("unknown snapshot: {0}")]
    Unknown(String),
    #[error("prove fail: {0}")]
    NoProof(String),
}

impl From<SnapshotError> for VfsError {
    fn from(e: SnapshotError) -> Self {
        match e {
            SnapshotError::Unknown(s) => Self::NotFound(s),
            SnapshotError::NoProof(s) => Self::ProveFail(s),
        }
    }
}

/// Snapshot store: save the live view, restore it later.
#[derive(Debug, Default)]
pub struct Snapshots {
    saved: BTreeMap<String, Snapshot>,
    counter: u64,
}

impl Snapshots {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Save the live view under `id`. Needs a non-empty proof.
    pub fn save(&mut self, id: &str, live: &LiveView, proof: &str) -> Result<Snapshot, SnapshotError> {
        if proof.is_empty() {
            return Err(SnapshotError::NoProof(id.into()));
        }
        self.counter += 1;
        let snap = Snapshot {
            id: id.into(),
            version: live.version,
            layers: live.layers.clone(),
            membership: live.membership.clone(),
            template_versions: live.template_versions.clone(),
            bindings: live.bindings.clone(),
            source_versions: live.source_versions.clone(),
            config: live.config.clone(),
            revisions: live.revisions.clone(),
        };
        self.saved.insert(id.into(), snap.clone());
        Ok(snap)
    }

    /// Restore one saved view into `live`. Swaps all fields at once.
    /// Live backend bytes stay where they are; only the view swaps.
    pub fn restore(&self, id: &str, live: &mut LiveView) -> Result<(), SnapshotError> {
        let snap = self.saved.get(id).ok_or_else(|| SnapshotError::Unknown(id.into()))?;
        live.layers = snap.layers.clone();
        live.membership = snap.membership.clone();
        live.template_versions = snap.template_versions.clone();
        live.bindings = snap.bindings.clone();
        live.source_versions = snap.source_versions.clone();
        live.config = snap.config.clone();
        live.revisions = snap.revisions.clone();
        live.version = snap.version;
        Ok(())
    }

    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.saved.keys().cloned().collect()
    }

    /// Encode one snapshot as JSON for trade or disk.
    #[must_use]
    pub fn to_json(snap: &Snapshot) -> String {
        serde_json::to_string(snap).unwrap_or_default()
    }

    /// Read one snapshot back from JSON.
    pub fn from_json(s: &str) -> Result<Snapshot, SnapshotError> {
        serde_json::from_str(s).map_err(|_| SnapshotError::Unknown("bad json".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live() -> LiveView {
        LiveView {
            layers: vec!["base".into(), "custom".into()],
            membership: BTreeMap::from([("/".into(), vec!["agent".into(), "memory".into()])]),
            template_versions: BTreeMap::from([("agent-env".into(), "1.0.0".into())]),
            bindings: BTreeMap::from([("/processes/active".into(), "proc-src".into())]),
            source_versions: BTreeMap::from([("proc-src".into(), "r42".into())]),
            config: BTreeMap::from([("session".into(), "s1".into())]),
            revisions: BTreeMap::from([("mem".into(), "rev9".into())]),
            version: 7,
        }
    }

    #[test]
    fn save_and_restore_same_tree() {
        let mut store = Snapshots::new();
        let before = live();
        let snap = store.save("s1", &before, "proof").unwrap();
        assert_eq!(snap.version, 7);
        // Live drifts.
        let mut now = LiveView { layers: vec!["other".into()], version: 8, ..before.clone() };
        store.restore("s1", &mut now).unwrap();
        assert_eq!(now.layers, before.layers);
        assert_eq!(now.membership, before.membership);
        assert_eq!(now.template_versions, before.template_versions);
        assert_eq!(now.bindings, before.bindings);
        assert_eq!(now.source_versions, before.source_versions);
        assert_eq!(now.config, before.config);
        assert_eq!(now.revisions, before.revisions);
        assert_eq!(now.version, before.version);
    }

    #[test]
    fn json_round_trip_keeps_view() {
        let mut store = Snapshots::new();
        let snap = store.save("s1", &live(), "p").unwrap();
        let s = Snapshots::to_json(&snap);
        let back = Snapshots::from_json(&s).unwrap();
        assert_eq!(snap, back);
    }

    #[test]
    fn proof_and_unknown_fail_clean() {
        let mut store = Snapshots::new();
        assert!(matches!(
            store.save("s1", &live(), "").unwrap_err(),
            SnapshotError::NoProof(_)
        ));
        let mut l = live();
        assert_eq!(
            store.restore("ghost", &mut l).unwrap_err(),
            SnapshotError::Unknown("ghost".into())
        );
    }
}
