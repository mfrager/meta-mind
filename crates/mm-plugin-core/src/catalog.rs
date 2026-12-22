//! Small coordinated catalog IDs only (design §3.6).

/// 25 resource IDs: the 18 core faces, the 2 VFS bindings, and the 5 Talk faces.
/// VFS providers and layers register as `vfs.provider.*` and `vfs.layer.*`.
pub const ALL_RESOURCES: &[&str] = &[
    "runtime.context",
    "runtime.scheduler",
    "runtime.audit",
    "identity.service",
    "conversation.history",
    "prompt.assemble",
    "graph.query",
    "graph.mutate",
    "memory.store",
    "memory.recall",
    "memory.policy",
    "agent.manage",
    "llm.complete",
    "llm.embeddings",
    "tools.execute",
    "capabilities.resolve",
    "environment.files",
    "environment.exec",
    "vfs.provider.memory",
    "vfs.layer.crm",
    "data.store",
    "context.manage",
    "frames.manage",
    "tasks.manage",
    "schedules.manage",
];

/// 5 broadcast events fixed by the plan.
pub const ALL_EVENTS: &[&str] = &[
    "session.lifecycle",
    "plugin.lifecycle",
    "tool.lifecycle",
    "agent.lifecycle",
    "data.changed",
];

/// True when `id` is a known resource contract id.
///
/// The fixed catalog IDs stay exact. VFS providers and layers also accept
/// `vfs.provider.<name>` and `vfs.layer.<name>`, where `<name>` is non-empty
/// and uses only lowercase letters, digits, and hyphens.
#[must_use]
pub fn is_known_resource(id: &str) -> bool {
    if ALL_RESOURCES.contains(&id) {
        return true;
    }
    for prefix in ["vfs.provider.", "vfs.layer."] {
        if let Some(name) = id.strip_prefix(prefix) {
            return !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-');
        }
    }
    false
}

/// True when `id` is a known broadcast event id.
#[must_use]
pub fn is_known_event(id: &str) -> bool {
    ALL_EVENTS.contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_25_plus_5() {
        assert_eq!(ALL_RESOURCES.len(), 25);
        assert_eq!(ALL_EVENTS.len(), 5);
        assert!(is_known_resource("memory.recall"));
        assert!(is_known_resource("vfs.provider.memory"));
        assert!(is_known_resource("vfs.layer.crm"));
        assert!(is_known_resource("data.store"));
        assert!(is_known_resource("context.manage"));
        assert!(is_known_resource("frames.manage"));
        assert!(is_known_resource("tasks.manage"));
        assert!(is_known_resource("schedules.manage"));
        assert!(is_known_event("data.changed"));
        assert!(!is_known_resource("memory.service"));
        assert!(!is_known_event("memory.stored"));
    }

    #[test]
    fn vfs_provider_and_layer_names_accept_talk_ids() {
        assert!(is_known_resource("vfs.provider.rdf"));
        assert!(is_known_resource("vfs.layer.talk"));
        assert!(is_known_resource("vfs.provider.my-store-2"));
    }

    #[test]
    fn vfs_provider_and_layer_names_reject_bad_ids() {
        for bad in [
            "vfs.provider.",
            "vfs.layer.",
            "vfs.layer.Bad",
            "vfs.provider.bad_name",
            "vfs.provider.rdf/extra",
            "vfs.other.talk",
        ] {
            assert!(!is_known_resource(bad), "{bad}");
        }
    }
}
