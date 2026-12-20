//! Small coordinated catalog IDs only (design §3.6).

/// 20 resource IDs: the 18 core faces plus the 2 VFS bindings.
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
#[must_use]
pub fn is_known_resource(id: &str) -> bool {
    ALL_RESOURCES.contains(&id)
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
    fn catalog_has_20_plus_5() {
        assert_eq!(ALL_RESOURCES.len(), 20);
        assert_eq!(ALL_EVENTS.len(), 5);
        assert!(is_known_resource("memory.recall"));
        assert!(is_known_resource("vfs.provider.memory"));
        assert!(is_known_resource("vfs.layer.crm"));
        assert!(is_known_event("data.changed"));
        assert!(!is_known_resource("memory.service"));
        assert!(!is_known_event("memory.stored"));
    }
}
