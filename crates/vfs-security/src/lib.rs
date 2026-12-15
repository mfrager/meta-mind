//! `vfs-security` — Phase 7 rights, limits, atomic edits (design §4, §11).
//!
//! Rights check twice: once at resolve, once before the source runs.
//! Denied reads fail as denied, never as missing.
//! One agent cannot see a new agent's nodes.
//! Writes touch only allowed fields.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use thiserror::Error;
use vfs_projection::VfsError;

/// One per-node rule. `None` fields inherit from the parent dir.
#[derive(Debug, Clone, Default)]
pub struct NodeRule {
    pub allow_read: Option<bool>,
    pub allow_write: Option<bool>,
}

/// One layer-wide rule. Applies when no node rule sets a value.
#[derive(Debug, Clone, Default)]
pub struct LayerRule {
    pub layer: String,
    pub allow_read: bool,
    pub allow_write: bool,
}

/// Full rights store: node rules, dir inherit, layer rules, owners.
#[derive(Debug, Clone, Default)]
pub struct RightsStore {
    rules: HashMap<String, NodeRule>,
    parents: HashMap<String, String>,
    layers: HashMap<String, LayerRule>,
    owners: HashMap<String, String>,
    caps: HashMap<String, HashSet<String>>,
}

impl RightsStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the parent dir of one node id. Used for inherit.
    pub fn set_parent(&mut self, node: &str, parent: &str) {
        self.parents.insert(node.into(), parent.into());
    }

    /// Set one node rule.
    pub fn set_rule(&mut self, node: &str, rule: NodeRule) {
        self.rules.insert(node.into(), rule);
    }

    /// Add one layer rule.
    pub fn add_layer(&mut self, rule: LayerRule) {
        self.layers.insert(rule.layer.clone(), rule);
    }

    /// Set the owner agent of one node subtree root.
    pub fn set_owner(&mut self, node: &str, agent: &str) {
        self.owners.insert(node.into(), agent.into());
    }

    /// Grant one call cap (e.g. `read`, `write`) to one agent.
    pub fn grant(&mut self, agent: &str, cap: &str) {
        self.caps.entry(agent.into()).or_default().insert(cap.into());
    }

    fn parent_of(&self, node: &str) -> Option<String> {
        if let Some(p) = self.parents.get(node) {
            return Some(p.clone());
        }
        // Fall back to the path parent, so new child paths inherit.
        let trim = node.trim_end_matches('/');
        let pos = trim.rfind('/')?;
        if pos == 0 {
            return Some("/".into());
        }
        Some(trim[..pos].into())
    }

    fn owner_of(&self, node: &str) -> Option<String> {
        let mut cur = node.to_string();
        loop {
            if let Some(o) = self.owners.get(cur.as_str()) {
                return Some(o.clone());
            }
            match self.parent_of(cur.as_str()) {
                Some(p) => cur = p,
                None => return None,
            }
            if cur.is_empty() {
                return None;
            }
        }
    }

    fn rule_of(&self, node: &str, layer: Option<&str>) -> (bool, bool) {
        let mut read: Option<bool> = None;
        let mut write: Option<bool> = None;
        let mut cur: Option<String> = Some(node.into());
        while let Some(id) = cur {
            if let Some(r) = self.rules.get(id.as_str()) {
                if read.is_none() {
                    read = r.allow_read;
                }
                if write.is_none() {
                    write = r.allow_write;
                }
            }
            if read.is_some() && write.is_some() {
                break;
            }
            cur = self.parent_of(id.as_str());
        }
        if let Some(l) = layer.and_then(|l| self.layers.get(l)) {
            if read.is_none() {
                read = Some(l.allow_read);
            }
            if write.is_none() {
                write = Some(l.allow_write);
            }
        }
        (read.unwrap_or(true), write.unwrap_or(false))
    }

    /// Check at resolve time. Hidden-from-other-agent reads miss.
    /// Same-agent or unowned denied reads fail loud.
    pub fn check_resolve(
        &self,
        agent: &str,
        cap: &str,
        node: &str,
        layer: Option<&str>,
    ) -> Result<(), VfsError> {
        if !self.caps.get(agent).map(|s| s.contains(cap)).unwrap_or(true) {
            return Err(VfsError::Denied(format!("{agent} lacks {cap}")));
        }
        if let Some(owner) = self.owner_of(node) {
            if owner.as_str() != agent {
                return Err(VfsError::NotFound(node.into()));
            }
        }
        let (read, write) = self.rule_of(node, layer);
        let ok = if cap == "write" { write } else { read };
        if ok {
            Ok(())
        } else {
            Err(VfsError::Denied(node.into()))
        }
    }

    /// Check again just before the source runs. Same rules apply.
    pub fn check_source(
        &self,
        agent: &str,
        cap: &str,
        node: &str,
        layer: Option<&str>,
    ) -> Result<(), VfsError> {
        self.check_resolve(agent, cap, node, layer)
    }

    /// Writes touch only allowed fields. Deny unknown fields.
    pub fn check_fields(&self, allowed: &[&str], fields: &[&str]) -> Result<(), VfsError> {
        for f in fields {
            if !allowed.contains(f) {
                return Err(VfsError::Denied(format!("field {f} is closed")));
            }
        }
        Ok(())
    }
}

/// Hard limits for one call or one tree.
#[derive(Debug, Clone)]
pub struct Limits {
    pub max_entries: usize,
    pub max_file_bytes: usize,
    pub max_template_depth: usize,
    pub max_template_count: usize,
    pub max_walk_depth: usize,
    pub max_calls: usize,
    pub max_query_cost: u64,
    pub source_timeout_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 10_000,
            max_file_bytes: 16 * 1024 * 1024,
            max_template_depth: 8,
            max_template_count: 256,
            max_walk_depth: 32,
            max_calls: 128,
            max_query_cost: 10_000,
            source_timeout_ms: 5_000,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LimitError {
    #[error("too many entries: {0}")]
    TooManyEntries(usize),
    #[error("file too large: {0}")]
    TooLarge(usize),
    #[error("template too deep: {0}")]
    TooDeep(usize),
    #[error("too many templates: {0}")]
    TooManyTemplates(usize),
    #[error("walk too deep: {0}")]
    WalkTooDeep(usize),
    #[error("too many calls: {0}")]
    TooManyCalls(usize),
    #[error("query too costly: {0}")]
    QueryTooCostly(u64),
    #[error("timeout: {0}ms")]
    Timeout(u64),
}

impl Limits {
    /// Check one listing size.
    pub fn check_entries(&self, n: usize) -> Result<(), LimitError> {
        if n > self.max_entries {
            return Err(LimitError::TooManyEntries(n));
        }
        Ok(())
    }

    /// Check one file body size.
    pub fn check_file(&self, n: usize) -> Result<(), LimitError> {
        if n > self.max_file_bytes {
            return Err(LimitError::TooLarge(n));
        }
        Ok(())
    }

    /// Check template depth and count.
    pub fn check_template(&self, depth: usize, count: usize) -> Result<(), LimitError> {
        if depth > self.max_template_depth {
            return Err(LimitError::TooDeep(depth));
        }
        if count > self.max_template_count {
            return Err(LimitError::TooManyTemplates(count));
        }
        Ok(())
    }

    /// Check walk depth, call count, query cost, elapsed time.
    pub fn check_run(
        &self,
        depth: usize,
        calls: usize,
        cost: u64,
        elapsed_ms: u64,
    ) -> Result<(), LimitError> {
        if depth > self.max_walk_depth {
            return Err(LimitError::WalkTooDeep(depth));
        }
        if calls > self.max_calls {
            return Err(LimitError::TooManyCalls(calls));
        }
        if cost > self.max_query_cost {
            return Err(LimitError::QueryTooCostly(cost));
        }
        if elapsed_ms > self.source_timeout_ms {
            return Err(LimitError::Timeout(elapsed_ms));
        }
        Ok(())
    }

    /// Map a limit fault into the fixed VFS error set.
    #[must_use]
    pub fn to_vfs(err: LimitError) -> VfsError {
        match err {
            LimitError::TooLarge(_) => VfsError::TooLarge("limit".into()),
            LimitError::Timeout(_) => VfsError::Timeout("limit".into()),
            LimitError::TooManyEntries(_)
            | LimitError::TooDeep(_)
            | LimitError::TooManyTemplates(_)
            | LimitError::WalkTooDeep(_)
            | LimitError::TooManyCalls(_)
            | LimitError::QueryTooCostly(_) => VfsError::BadInput("limit".into()),
        }
    }
}

/// One staged structural edit. Commit is atomic: all or nothing.
#[derive(Debug, Clone)]
pub struct StagedEdit {
    pub adds: Vec<(String, String)>,
    pub drops: Vec<String>,
    pub proof: String,
}

/// Apply staged edits to a plain path set. Proves, checks rights,
/// then commits at once and bumps the version.
pub fn commit_edit(
    rights: &RightsStore,
    agent: &str,
    staged: &StagedEdit,
    paths: &mut HashSet<String>,
    version: &mut u64,
) -> Result<(), VfsError> {
    if staged.proof.is_empty() {
        return Err(VfsError::ProveFail("empty proof".into()));
    }
    for (_, path) in &staged.adds {
        rights.check_source(agent, "write", path, None)?;
    }
    for path in &staged.drops {
        rights.check_source(agent, "write", path, None)?;
    }
    for (_, path) in &staged.adds {
        paths.insert(path.clone());
    }
    for path in &staged.drops {
        paths.remove(path);
    }
    *version += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> RightsStore {
        let mut s = RightsStore::new();
        s.set_parent("/agent/alice/note.md", "/agent/alice");
        s.set_parent("/agent/alice", "/agent");
        s.set_parent("/agent", "/");
        s.set_owner("/agent/alice", "alice");
        s.set_rule("/agent/alice", NodeRule { allow_read: Some(true), allow_write: Some(true) });
        s.set_rule("/secrets", NodeRule { allow_read: Some(false), allow_write: Some(false) });
        s
    }

    #[test]
    fn denied_reads_fail_as_denied() {
        let s = store();
        let err = s.check_resolve("alice", "read", "/secrets", None).unwrap_err();
        assert!(matches!(err, VfsError::Denied(_)));
        // Denied is loud, not missing.
        assert!(!matches!(err, VfsError::NotFound(_)));
    }

    #[test]
    fn one_agent_cannot_see_new_agent_nodes() {
        let s = store();
        // Bob's view of Alice's node misses, even though Alice can read it.
        assert!(s.check_resolve("alice", "read", "/agent/alice/note.md", None).is_ok());
        let err = s.check_resolve("bob", "read", "/agent/alice/note.md", None).unwrap_err();
        assert!(matches!(err, VfsError::NotFound(_)));
    }

    #[test]
    fn source_check_matches_resolve() {
        let s = store();
        assert!(s.check_source("alice", "read", "/agent/alice/note.md", None).is_ok());
        assert!(s.check_source("alice", "read", "/secrets", None).is_err());
    }

    #[test]
    fn writes_touch_only_allowed_fields() {
        let s = store();
        assert!(s.check_fields(&["status", "label"], &["status"]).is_ok());
        let err = s.check_fields(&["status"], &["secret"]).unwrap_err();
        assert!(matches!(err, VfsError::Denied(_)));
    }

    #[test]
    fn limits_map_to_fixed_errors() {
        let l = Limits::default();
        assert!(l.check_entries(1).is_ok());
        assert!(matches!(l.check_entries(usize::MAX).unwrap_err(), LimitError::TooManyEntries(_)));
        assert!(matches!(Limits::to_vfs(LimitError::TooLarge(9)), VfsError::TooLarge(_)));
        assert!(matches!(Limits::to_vfs(LimitError::Timeout(9)), VfsError::Timeout(_)));
        assert!(l.check_run(1, 1, 1, 1).is_ok());
        assert!(l.check_run(9999, 1, 1, 1).is_err());
    }

    #[test]
    fn edits_commit_atomically() {
        let s = store();
        let mut paths: HashSet<String> = ["/a".to_string()].into_iter().collect();
        let mut v = 1;
        // Alice owns /agent/alice; use paths under it for writes.
        let staged = StagedEdit {
            adds: vec![("n1".into(), "/agent/alice/b".into())],
            drops: vec!["/agent/alice/b".into(), "/agent/alice/ghost".into()],
            proof: "p".into(),
        };
        // Drop of a path that still needs rights: check runs first on adds.
        // Both adds and drops sit under Alice's owned tree, so commit works.
        commit_edit(&s, "alice", &staged, &mut paths, &mut v).unwrap();
        assert_eq!(v, 2);
        assert!(!paths.contains("/agent/alice/b"));
        // Empty proof fails before any change.
        let bad = StagedEdit { adds: vec![], drops: vec![], proof: "".into() };
        assert!(matches!(
            commit_edit(&s, "alice", &bad, &mut paths, &mut v).unwrap_err(),
            VfsError::ProveFail(_)
        ));
        assert_eq!(v, 2);
    }
}
