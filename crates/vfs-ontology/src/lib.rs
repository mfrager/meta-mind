//! `vfs-ontology` — Phase 4 VFSO subset (design §4.3).
//!
//! Names only. No logic lives here.

#![forbid(unsafe_code)]

/// Namespace prefixes.
pub const NS_VFS: &str = "vfs";
pub const NS_VFSP: &str = "vfsp";
pub const NS_VFSTPL: &str = "vfstpl";
pub const NS_VFSL: &str = "vfsl";
pub const NS_VFSM: &str = "vfsm";

/// Namespace URIs.
pub const URI_VFS: &str = "urn:vfs:ontology#";
pub const URI_VFSP: &str = "urn:vfs:provider#";
pub const URI_VFSTPL: &str = "urn:vfs:template#";
pub const URI_VFSL: &str = "urn:vfs:layer#";
pub const URI_VFSM: &str = "urn:vfs:metadata#";

/// Core classes: 14 names from the plan.
pub const CORE_CLASSES: &[&str] = &[
    "Filesystem",
    "Namespace",
    "Node",
    "Directory",
    "File",
    "Mount",
    "Link",
    "Alias",
    "Entry",
    "NodeType",
    "AccessPolicy",
    "Metadata",
    "Snapshot",
    "View",
];

/// Behavior classes: 13 names from the plan.
pub const BEHAVIOR_CLASSES: &[&str] = &[
    "Provider",
    "DataSource",
    "ReadOperation",
    "WriteOperation",
    "ListOperation",
    "Template",
    "Parameter",
    "Binding",
    "Instance",
    "Layer",
    "LayerSet",
    "ConflictPolicy",
    "MetadataProjection",
];

/// Core relations: 17 names from the plan.
pub const RELATIONS: &[&str] = &[
    "hasRoot",
    "contains",
    "parent",
    "hasEntry",
    "entryNode",
    "hasMount",
    "targets",
    "hasType",
    "hasProvider",
    "hasDataSource",
    "hasReadOperation",
    "hasWriteOperation",
    "hasListOperation",
    "hasTemplate",
    "hasLayer",
    "hasMetadata",
    "hasAccessPolicy",
];

/// Datatype fields: 11 names from the plan.
pub const FIELDS: &[&str] = &[
    "name",
    "mediaType",
    "readable",
    "writable",
    "executable",
    "dynamic",
    "visible",
    "cacheTTL",
    "createdAt",
    "modifiedAt",
    "version",
];

/// Fixed named graphs: 9 names from the plan.
pub const NAMED_GRAPHS: &[&str] = &[
    "ontology",
    "types",
    "definitions",
    "instances",
    "templates",
    "layers",
    "metadata",
    "provenance",
    "validation",
];

/// URN for one fixed named graph.
#[must_use]
pub fn named_graph(name: &str) -> String {
    format!("urn:vfs:{name}")
}

/// URN for one runtime instance graph.
#[must_use]
pub fn instance_graph(id: &str) -> String {
    format!("urn:vfs:instance:{id}")
}

/// True when `name` is a core class.
#[must_use]
pub fn is_core_class(name: &str) -> bool {
    CORE_CLASSES.contains(&name)
}

/// True when `name` is a behavior class.
#[must_use]
pub fn is_behavior_class(name: &str) -> bool {
    BEHAVIOR_CLASSES.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subset_counts_match_plan() {
        assert_eq!(CORE_CLASSES.len(), 14);
        assert_eq!(BEHAVIOR_CLASSES.len(), 13);
        assert_eq!(RELATIONS.len(), 17);
        assert_eq!(FIELDS.len(), 11);
        assert_eq!(NAMED_GRAPHS.len(), 9);
    }

    #[test]
    fn graphs_use_stable_urns() {
        assert_eq!(named_graph("definitions"), "urn:vfs:definitions");
        assert_eq!(instance_graph("a1"), "urn:vfs:instance:a1");
        assert!(is_core_class("Directory"));
        assert!(is_behavior_class("Provider"));
        assert!(!is_core_class("Provider"));
    }
}
