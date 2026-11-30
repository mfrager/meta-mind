//! Stable IRIs and named graphs for the Being substrate.
//!
//! The graph must explicitly distinguish the Being from the user. Identity is
//! never inferred from the runtime process or conversation; it comes from
//! configuration (see [`crate::seed`]) or explicit user-provided facts.

/// Namespace prefix for Being-substrate predicates and classes.
pub const MM_NS: &str = "urn:mm:";
/// Predicate namespace (`urn:mm:name`, `urn:mm:currentTopic`, ...).
pub const MM_PRED_NS: &str = "urn:mm:";
/// Class namespace for `mm:Being`, `mm:Person`, `mm:Topic`, `mm:Conversation`.
pub const MM_CLASS_NS: &str = "urn:mm:";

/// The Being itself.
pub const BEING_SELF: &str = "urn:mm:being:self";
/// The primary user.
pub const PERSON_USER: &str = "urn:mm:person:user";
/// The persistent conversation object.
pub const CONVERSATION_CURRENT: &str = "urn:mm:conversation:current";
/// The separately managed current topic.
pub const TOPIC_CURRENT: &str = "urn:mm:topic:current";

/// Controller-level sentinel for "no topic established".
///
/// This is never persisted as a topic resource or literal. When the topic
/// graph holds no label, the controller layer normalizes to `<None>`.
pub const TOPIC_NONE_SENTINEL: &str = "<None>";

/// Named graph IRIs owned by each subsystem module.
pub mod graphs {
    /// Identity subsystem graph.
    pub const IDENTITY: &str = "urn:mm:graph:identity";
    /// User subsystem graph.
    pub const USER: &str = "urn:mm:graph:user";
    /// Conversation + topic graph.
    pub const CONVERSATION: &str = "urn:mm:graph:conversation";
    /// Memory subsystem graph.
    pub const MEMORY: &str = "urn:mm:graph:memory";
    /// Goals subsystem graph.
    pub const GOALS: &str = "urn:mm:graph:goals";
    /// Cognition subsystem graph.
    pub const COGNITION: &str = "urn:mm:graph:cognition";
    /// Agent sessions graph.
    pub const AGENT: &str = "urn:mm:graph:agent";
    /// Capability registry graph.
    pub const CAPABILITIES: &str = "urn:mm:graph:capabilities";
}

/// All known named graphs (identity through capabilities).
#[must_use]
pub fn all_graphs() -> &'static [&'static str] {
    &[
        graphs::IDENTITY,
        graphs::USER,
        graphs::CONVERSATION,
        graphs::MEMORY,
        graphs::GOALS,
        graphs::COGNITION,
        graphs::AGENT,
        graphs::CAPABILITIES,
    ]
}

/// Returns true when `iri` is one of the known `urn:mm:graph:*` graphs.
#[must_use]
pub fn is_known_graph(iri: &str) -> bool {
    all_graphs().contains(&iri)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_iris_are_stable() {
        assert_eq!(BEING_SELF, "urn:mm:being:self");
        assert_eq!(PERSON_USER, "urn:mm:person:user");
        assert_eq!(CONVERSATION_CURRENT, "urn:mm:conversation:current");
        assert_eq!(TOPIC_CURRENT, "urn:mm:topic:current");
    }

    #[test]
    fn sentinel_is_never_a_persisted_resource() {
        assert_eq!(TOPIC_NONE_SENTINEL, "<None>");
        assert!(!is_known_graph(TOPIC_NONE_SENTINEL));
    }

    #[test]
    fn all_graphs_are_known() {
        for graph in all_graphs() {
            assert!(is_known_graph(graph), "{graph}");
        }
        assert!(!is_known_graph("urn:mm:graph:bogus"));
    }
}
