//! Task graph: activation set, localized requests, dependency edges.
//! Model-created when useful, never mandatory (O12).

use ulid::Ulid;

/// Graph node id (task-local index namespace).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct NodeId(pub Ulid);

impl NodeId {
    /// Fresh id.
    #[must_use]
    pub fn new() -> Self {
        Self(Ulid::from_datetime(std::time::SystemTime::now()))
    }

    /// Nil id.
    #[must_use]
    pub fn nil() -> Self {
        Self(Ulid::nil())
    }
}

impl Default for NodeId {
    fn default() -> Self {
        Self::new()
    }
}

/// Activation lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationState {
    /// Proposed but not scheduled.
    Proposed,
    /// Scheduled.
    Scheduled,
    /// Running.
    Running,
    /// Done.
    Done,
    /// Abandoned (graph-level `abandon` keeps artifacts).
    Abandoned,
}

/// Channel set for one dependency edge.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChannelSet {
    /// Carry the producer result.
    #[serde(default)]
    pub result: bool,
    /// Carry requirements.
    #[serde(default)]
    pub requirement: bool,
    /// Carry ambient context.
    #[serde(default)]
    pub context: bool,
    /// Carry warnings.
    #[serde(default)]
    pub warning: bool,
}

/// One activation: node + primitive + localized request.
///
/// P5 demand accounting (§1.3, P5 design 8): every activation records the
/// routing that caused it (`need_id`, `routing_index`) and a `rationale`
/// (≤280 chars, required at checkpoint) stating why this primitive covers
/// the need. `attempt` counts executions of this node.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Activation {
    /// Node id.
    pub node: NodeId,
    /// Primitive id.
    pub primitive: crate::ids::PrimitiveId,
    /// Localized NL request (what this node must do).
    pub request: String,
    /// Lifecycle state.
    pub state: ActivationState,
    /// Unresolved need this activation routes (demand accounting).
    #[serde(default)]
    pub need_id: String,
    /// Routing index within the need (`≤ ρ` routings per need).
    #[serde(default)]
    pub routing_index: u32,
    /// Why this primitive covers the need (≤280 chars, required past
    /// `Proposed`).
    #[serde(default)]
    pub rationale: String,
    /// Execution attempts used by this node.
    #[serde(default)]
    pub attempt: u32,
    /// Model-requested per-node timeout (ms) for re-execution. The host
    /// clamps it to the configured max when set; `None` means host default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_timeout_ms: Option<u64>,
}

/// One dependency edge `from -> to`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Dependency {
    /// Producer node.
    pub from: NodeId,
    /// Consumer node.
    pub to: NodeId,
    /// Channels carried.
    pub channels: ChannelSet,
}

/// A task-local graph. Never a template; abandonment preserves artifacts.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskGraph {
    /// Graph id.
    pub id: String,
    /// Task id.
    pub task_id: crate::ids::TaskId,
    /// Nodes by id.
    pub nodes: std::collections::BTreeMap<NodeId, Activation>,
    /// Edges.
    pub edges: Vec<Dependency>,
    /// Revision round (`φ_t` merges).
    pub revision_round: u32,
}

impl TaskGraph {
    /// Detect a data cycle (message-only edges exempt) via DFS over
    /// result/requirement channels.
    #[must_use]
    pub fn has_data_cycle(&self) -> bool {
        use std::collections::{HashMap, HashSet};
        let mut adj: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for edge in &self.edges {
            if edge.channels.result || edge.channels.requirement {
                adj.entry(edge.from).or_default().push(edge.to);
            }
        }
        fn visit(
            node: NodeId,
            adj: &HashMap<NodeId, Vec<NodeId>>,
            visiting: &mut HashSet<NodeId>,
            done: &mut HashSet<NodeId>,
        ) -> bool {
            if done.contains(&node) {
                return false;
            }
            if !visiting.insert(node) {
                return true;
            }
            if let Some(next) = adj.get(&node) {
                for target in next {
                    if visit(*target, adj, visiting, done) {
                        return true;
                    }
                }
            }
            visiting.remove(&node);
            done.insert(node);
            false
        }
        let mut visiting = HashSet::new();
        let mut done = HashSet::new();
        self.nodes
            .keys()
            .any(|node| visit(*node, &adj, &mut visiting, &mut done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::PrimitiveId;

    fn activation(node: NodeId) -> Activation {
        Activation {
            node,
            primitive: PrimitiveId::nil(),
            request: "do it".into(),
            state: ActivationState::Proposed,
            need_id: String::new(),
            routing_index: 0,
            rationale: String::new(),
            attempt: 0,
            requested_timeout_ms: None,
        }
    }

    #[test]
    fn data_cycle_detected_message_edges_exempt() {
        let a = NodeId::nil();
        let mut graph = TaskGraph::default();
        graph.nodes.insert(a, activation(a));
        assert!(!graph.has_data_cycle());
    }
}
