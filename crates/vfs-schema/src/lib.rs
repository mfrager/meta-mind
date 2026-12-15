//! `vfs-schema` — Phase 4 SHACL closed rules (design §4.3).
//!
//! Five checks. Fail means bad definition. Never fix in silence.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;
use vfs_types::{DefSet, NodeKind};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SchemaError {
    #[error("duplicate node id: {0}")]
    DuplicateId(String),
    #[error("entry misses target: {0}")]
    MissingTarget(String),
    #[error("entry has many targets: {0}")]
    ManyTargets(String),
    #[error("duplicate name in dir: {0} / {1}")]
    DuplicateName(String, String),
    #[error("writable file needs write path: {0}")]
    NoWritePath(String),
    #[error("dynamic dir needs list path: {0}")]
    NoListPath(String),
}

/// Check all five closed rules on one definition set.
pub fn check(defs: &DefSet) -> Result<(), SchemaError> {
    check_one_id(defs)?;
    check_one_target(defs)?;
    check_one_name_per_dir(defs)?;
    check_write_path(defs)?;
    check_list_path(defs)?;
    Ok(())
}

/// Rule 1: one id per node. Dupes fail.
fn check_one_id(defs: &DefSet) -> Result<(), SchemaError> {
    let mut seen = BTreeSet::new();
    for n in &defs.nodes {
        if !seen.insert(n.id.0.clone()) {
            return Err(SchemaError::DuplicateId(n.id.0.clone()));
        }
    }
    Ok(())
}

/// Rule 2: one target per entry. Empty or multi targets fail.
fn check_one_target(defs: &DefSet) -> Result<(), SchemaError> {
    for e in &defs.entries {
        if e.target.0.is_empty() {
            return Err(SchemaError::MissingTarget(e.id.clone()));
        }
        // Multi-target form cannot exist in the type. Guard the packed form.
        if e.target.0.contains(',') {
            return Err(SchemaError::ManyTargets(e.id.clone()));
        }
    }
    Ok(())
}

/// Rule 3: one name per dir. Same parent plus same name fails.
fn check_one_name_per_dir(defs: &DefSet) -> Result<(), SchemaError> {
    let mut seen: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    for e in &defs.entries {
        let key = (e.parent.0.as_str(), e.name.as_str());
        if seen.insert(key, e.id.as_str()).is_some() {
            return Err(SchemaError::DuplicateName(e.parent.0.clone(), e.name.clone()));
        }
    }
    Ok(())
}

/// Rule 4: writable file needs a write path.
fn check_write_path(defs: &DefSet) -> Result<(), SchemaError> {
    let paths: BTreeSet<&str> = defs.write_paths.iter().map(|id| id.0.as_str()).collect();
    for n in &defs.nodes {
        if let NodeKind::File { writable: true, .. } = n.kind {
            if !paths.contains(n.id.0.as_str()) {
                return Err(SchemaError::NoWritePath(n.id.0.clone()));
            }
        }
    }
    Ok(())
}

/// Rule 5: dynamic dir needs a list path.
fn check_list_path(defs: &DefSet) -> Result<(), SchemaError> {
    let paths: BTreeSet<&str> = defs.list_paths.iter().map(|id| id.0.as_str()).collect();
    for n in &defs.nodes {
        if let NodeKind::Directory { dynamic: true } = n.kind {
            if !paths.contains(n.id.0.as_str()) {
                return Err(SchemaError::NoListPath(n.id.0.clone()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vfs_types::{Entry, Node, NodeId};

    fn dir(id: &str, dynamic: bool) -> Node {
        Node {
            id: NodeId(id.into()),
            kind: NodeKind::Directory { dynamic },
            name: id.into(),
            readable: true,
            visible: true,
            version: "1".into(),
        }
    }

    fn file(id: &str, writable: bool) -> Node {
        Node {
            id: NodeId(id.into()),
            kind: NodeKind::File { writable, media_type: "text/plain".into() },
            name: id.into(),
            readable: true,
            visible: true,
            version: "1".into(),
        }
    }

    fn entry(id: &str, parent: &str, name: &str, target: &str) -> Entry {
        Entry {
            id: id.into(),
            parent: NodeId(parent.into()),
            name: name.into(),
            target: NodeId(target.into()),
            layer: None,
        }
    }

    fn good() -> DefSet {
        DefSet {
            nodes: vec![dir("root", false), file("f1", false)],
            entries: vec![entry("e1", "root", "a.md", "f1")],
            write_paths: vec![],
            list_paths: vec![],
        }
    }

    #[test]
    fn good_defs_pass() {
        check(&good()).unwrap();
    }

    #[test]
    fn duplicate_id_fails() {
        let mut d = good();
        d.nodes.push(dir("root", false));
        assert!(matches!(check(&d), Err(SchemaError::DuplicateId(_))));
    }

    #[test]
    fn missing_target_fails() {
        let mut d = good();
        d.entries.push(entry("e2", "root", "b.md", ""));
        assert!(matches!(check(&d), Err(SchemaError::MissingTarget(_))));
    }

    #[test]
    fn duplicate_name_in_dir_fails() {
        let mut d = good();
        d.entries.push(entry("e2", "root", "a.md", "f1"));
        assert!(matches!(check(&d), Err(SchemaError::DuplicateName(_, _))));
    }

    #[test]
    fn writable_file_needs_write_path() {
        let mut d = good();
        d.nodes.push(file("w1", true));
        d.entries.push(entry("e2", "root", "w.md", "w1"));
        assert!(matches!(check(&d), Err(SchemaError::NoWritePath(_))));
    }

    #[test]
    fn dynamic_dir_needs_list_path() {
        let mut d = good();
        d.nodes.push(dir("live", true));
        d.entries.push(entry("e2", "root", "live", "live"));
        assert!(matches!(check(&d), Err(SchemaError::NoListPath(_))));
    }
}
