//! `vfs-deferred` — Phase 8 deferred seams (design §4, §11).
//!
//! Core has no `fuser`. The `NodeId` to inode map lives outside core.
//! `RdfProvider` stays narrow. `CommandProvider` stays read-only.
//! `graph.reasoner` and `graph.schema` stay narrow checks.
//! `Execute` and `Watch` stay reserved.
//! Deferred use fails clean as `unsupported` or `denied`.
//! It never returns a wrong result.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use thiserror::Error;
use vfs_projection::VfsError;

/// Deferred acts. All fail clean until a later phase owns them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferredOp {
    FuseMount,
    InodeMapInCore,
    OxigraphDirect,
    RdfFullWrite,
    RdfFullScan,
    CommandWrite,
    GraphReasonerFull,
    GraphSchemaFull,
    CoalesceMerge,
    ExecuteOp,
    WatchOp,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DeferredError {
    #[error("deferred: {0}")]
    Unsupported(String),
    #[error("deferred denied: {0}")]
    Denied(String),
}

impl From<DeferredError> for VfsError {
    fn from(e: DeferredError) -> Self {
        match e {
            DeferredError::Unsupported(s) => Self::Unsupported(s),
            DeferredError::Denied(s) => Self::Denied(s),
        }
    }
}

/// Guard one deferred act. Always fails clean. Never a wrong result.
pub fn guard(op: DeferredOp) -> Result<(), DeferredError> {
    match op {
        DeferredOp::FuseMount => Err(DeferredError::Unsupported("fuse mount lives outside core".into())),
        DeferredOp::InodeMapInCore => {
            Err(DeferredError::Unsupported("inode map lives outside core".into()))
        }
        DeferredOp::OxigraphDirect => {
            Err(DeferredError::Unsupported("oxigraph plugs in later, behind the store trait".into()))
        }
        DeferredOp::RdfFullWrite => Err(DeferredError::Unsupported("rdf stays narrow reads".into())),
        DeferredOp::RdfFullScan => Err(DeferredError::Unsupported("rdf stays targeted reads".into())),
        DeferredOp::CommandWrite => Err(DeferredError::Unsupported("commands stay read-only".into())),
        DeferredOp::GraphReasonerFull => {
            Err(DeferredError::Unsupported("reasoner stays a narrow check".into()))
        }
        DeferredOp::GraphSchemaFull => {
            Err(DeferredError::Unsupported("schema stays a narrow check".into()))
        }
        DeferredOp::CoalesceMerge => {
            Err(DeferredError::Unsupported("coalesce stays open in ConflictPolicy".into()))
        }
        DeferredOp::ExecuteOp => Err(DeferredError::Unsupported("execute stays reserved".into())),
        DeferredOp::WatchOp => Err(DeferredError::Unsupported("watch stays reserved".into())),
    }
}

/// Core has no `fuser` dep. This stays false.
#[must_use]
pub fn core_has_fuser() -> bool {
    false
}

/// `NodeId` to inode map. Lives in this crate, outside core.
#[derive(Debug, Default)]
pub struct InodeMap {
    to_inode: HashMap<String, u64>,
    to_node: HashMap<u64, String>,
    next: u64,
}

impl InodeMap {
    #[must_use]
    pub fn new() -> Self {
        Self { to_inode: HashMap::new(), to_node: HashMap::new(), next: 1 }
    }

    /// Map one node id to a stable inode number.
    pub fn inode_for(&mut self, node: &str) -> u64 {
        if let Some(n) = self.to_inode.get(node) {
            return *n;
        }
        self.next += 1;
        let n = self.next;
        self.to_inode.insert(node.into(), n);
        self.to_node.insert(n, node.into());
        n
    }

    /// Map one inode back to its node id. Missing inodes miss.
    #[must_use]
    pub fn node_for(&self, inode: u64) -> Option<&str> {
        self.to_node.get(&inode).map(String::as_str)
    }
}

/// Narrow RDF use. Only subject reads pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RdfUse {
    ReadSubject,
    Write,
    FullScan,
}

/// Check one RDF use. Writes and scans fail clean.
pub fn rdf_allows(use_: RdfUse) -> Result<(), DeferredError> {
    match use_ {
        RdfUse::ReadSubject => Ok(()),
        RdfUse::Write => Err(guard(DeferredOp::RdfFullWrite).unwrap_err()),
        RdfUse::FullScan => Err(guard(DeferredOp::RdfFullScan).unwrap_err()),
    }
}

/// Narrow command use. Reads and lists pass. Writes fail clean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandUse {
    Read,
    List,
    Write,
}

/// Check one command use.
pub fn command_allows(use_: CommandUse) -> Result<(), DeferredError> {
    match use_ {
        CommandUse::Read | CommandUse::List => Ok(()),
        CommandUse::Write => Err(guard(DeferredOp::CommandWrite).unwrap_err()),
    }
}

/// Narrow graph check. Only closed-shape checks pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphCheck {
    ClosedShape,
    FullReason,
    FullSchema,
}

/// Check one graph check.
pub fn graph_allows(check: GraphCheck) -> Result<(), DeferredError> {
    match check {
        GraphCheck::ClosedShape => Ok(()),
        GraphCheck::FullReason => Err(guard(DeferredOp::GraphReasonerFull).unwrap_err()),
        GraphCheck::FullSchema => Err(guard(DeferredOp::GraphSchemaFull).unwrap_err()),
    }
}

/// Reserved `Execute`. Always fails clean.
pub fn reserved_execute() -> Result<(), DeferredError> {
    guard(DeferredOp::ExecuteOp)
}

/// Reserved `Watch`. Always fails clean.
pub fn reserved_watch() -> Result<(), DeferredError> {
    guard(DeferredOp::WatchOp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_holds_no_fuser() {
        assert!(!core_has_fuser());
        assert!(matches!(
            guard(DeferredOp::FuseMount).unwrap_err(),
            DeferredError::Unsupported(_)
        ));
        assert!(matches!(
            VfsError::from(guard(DeferredOp::FuseMount).unwrap_err()),
            VfsError::Unsupported(_)
        ));
    }

    #[test]
    fn inode_map_lives_outside_core() {
        let mut map = InodeMap::new();
        // Core guard rejects an in-core map, but this outer map works.
        assert!(matches!(
            guard(DeferredOp::InodeMapInCore).unwrap_err(),
            DeferredError::Unsupported(_)
        ));
        let a = map.inode_for("node:a");
        assert_eq!(map.inode_for("node:a"), a);
        assert_eq!(map.node_for(a), Some("node:a"));
        assert!(map.node_for(999_999).is_none());
    }

    #[test]
    fn rdf_stays_narrow() {
        assert!(rdf_allows(RdfUse::ReadSubject).is_ok());
        assert!(matches!(rdf_allows(RdfUse::Write).unwrap_err(), DeferredError::Unsupported(_)));
        assert!(matches!(
            rdf_allows(RdfUse::FullScan).unwrap_err(),
            DeferredError::Unsupported(_)
        ));
    }

    #[test]
    fn commands_stay_read_only() {
        assert!(command_allows(CommandUse::Read).is_ok());
        assert!(command_allows(CommandUse::List).is_ok());
        let err = command_allows(CommandUse::Write).unwrap_err();
        assert!(matches!(err, DeferredError::Unsupported(_)));
        assert!(matches!(VfsError::from(err), VfsError::Unsupported(_)));
    }

    #[test]
    fn reasoner_and_schema_stay_narrow() {
        assert!(graph_allows(GraphCheck::ClosedShape).is_ok());
        assert!(matches!(
            graph_allows(GraphCheck::FullReason).unwrap_err(),
            DeferredError::Unsupported(_)
        ));
        assert!(matches!(
            graph_allows(GraphCheck::FullSchema).unwrap_err(),
            DeferredError::Unsupported(_)
        ));
    }

    #[test]
    fn execute_and_watch_stay_reserved() {
        assert!(matches!(reserved_execute().unwrap_err(), DeferredError::Unsupported(_)));
        assert!(matches!(reserved_watch().unwrap_err(), DeferredError::Unsupported(_)));
        assert!(matches!(
            guard(DeferredOp::OxigraphDirect).unwrap_err(),
            DeferredError::Unsupported(_)
        ));
        assert!(matches!(
            guard(DeferredOp::CoalesceMerge).unwrap_err(),
            DeferredError::Unsupported(_)
        ));
    }
}
