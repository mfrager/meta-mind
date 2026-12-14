//! Graph store: task-local graphs, validation, JSON persistence.
//!
//! Validation rejects: data cycles (with the SCC path, NC14), unreachable
//! nodes (named), missing entry points, missing termination, empty or
//! over-long rationales at checkpoint, per-node attempt overruns, and
//! graphs over `max_nodes`. Message-only edges never block completion.
//! Persistence is `graph.json`; saves carry the expected revision so
//! concurrent edits are detected (last-writer wins is refused).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use mm_primitive_core::{
    Activation, ActivationState, ChannelSet, Dependency, NodeId, TaskGraph, TaskId,
};

use crate::config::GraphConfig;

/// Graph validation failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphValidationError {
    /// Too many nodes.
    #[error("too many nodes: {0} > {1}")]
    TooManyNodes(usize, usize),
    /// Unknown node referenced.
    #[error("unknown node: {0}")]
    UnknownNode(String),
    /// Self-edge.
    #[error("self-edge on node {0}")]
    SelfEdge(String),
    /// Data cycle with the SCC path (NC14: never stored as valid).
    #[error("data cycle: {0}")]
    Cycle(String),
    /// Node unreachable from any entry.
    #[error("unreachable node: {0}")]
    Unreachable(String),
    /// No entry point declared.
    #[error("no entry point: every graph names where execution starts")]
    NoEntryPoint,
    /// No termination (no sink and no round bound to stop at).
    #[error("no termination: declare a sink node or a round bound")]
    NoTermination,
    /// Non-proposed node without a rationale at checkpoint.
    #[error("node {0} past Proposed needs a rationale (why this primitive covers its need)")]
    EmptyRationale(String),
    /// Rationale over the char budget.
    #[error("node {0} rationale is {1} chars (max {2})")]
    RationaleTooLong(String, usize, usize),
    /// Node exceeded its attempt budget.
    #[error("node {0} attempt {1} exceeds per-node limit {2}")]
    AttemptLimit(String, u32, u32),
}

/// What validation established.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ValidationReport {
    /// Nodes checked.
    pub nodes: usize,
    /// Edges checked.
    pub edges: usize,
    /// Topological execution plan (one entry per round).
    pub plan: Vec<Vec<String>>,
    /// Checkpoint-strict (rationales enforced).
    pub checkpoint: bool,
}

/// Store telemetry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GraphEvent {
    /// Graph created.
    Created {
        /// Graph id.
        graph: String,
    },
    /// Graph edited (node/edge/request change).
    Edited {
        /// Graph id.
        graph: String,
        /// What changed.
        detail: String,
    },
    /// Graph validated.
    Validated {
        /// Graph id.
        graph: String,
        /// Checkpoint-strict.
        checkpoint: bool,
    },
    /// Graph abandoned (artifacts preserved, scheduling stops).
    Abandoned {
        /// Graph id.
        graph: String,
    },
    /// Round completed.
    Round {
        /// Graph id.
        graph: String,
        /// Round number.
        round: u32,
        /// Nodes executed.
        nodes_run: usize,
    },
    /// Revision applied.
    Revision {
        /// Graph id.
        graph: String,
        /// New revision round.
        revision_round: u32,
        /// Nodes revised.
        revised: usize,
        /// Nodes preserved.
        preserved: usize,
    },
    /// Demand counters recorded.
    Demand {
        /// Graph id.
        graph: String,
        /// Distinct needs.
        needs: u32,
        /// Routings.
        routings: u32,
        /// Activations.
        activations: u32,
    },
}

#[derive(Debug, Clone)]
struct VersionedGraph {
    graph: TaskGraph,
    revision: u64,
}

#[derive(Debug, Default)]
struct StoreState {
    graphs: HashMap<String, VersionedGraph>,
    events: Vec<GraphEvent>,
}

/// Task-local graph service.
#[derive(Debug, Default)]
pub struct GraphStore {
    state: Mutex<StoreState>,
    config: GraphConfig,
}

impl GraphStore {
    /// Store with default config.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Store with `config`.
    #[must_use]
    pub fn with_config(config: GraphConfig) -> Self {
        Self {
            state: Mutex::new(StoreState::default()),
            config,
        }
    }

    /// Config in force.
    #[must_use]
    pub fn config(&self) -> GraphConfig {
        self.config.clone()
    }

    /// Telemetry drain.
    #[must_use]
    pub fn events(&self) -> Vec<GraphEvent> {
        self.state.lock().expect("graph lock").events.clone()
    }

    /// Create a graph for `task` (O12: explicit creation, never automatic).
    pub fn create(&self, task: TaskId) -> String {
        let id = ulid::Ulid::from_datetime(std::time::SystemTime::now())
            .to_string()
            .to_ascii_lowercase();
        let mut state = self.state.lock().expect("graph lock");
        state.graphs.insert(
            id.clone(),
            VersionedGraph {
                graph: TaskGraph {
                    id: id.clone(),
                    task_id: task,
                    nodes: BTreeMap::new(),
                    edges: Vec::new(),
                    revision_round: 0,
                },
                revision: 0,
            },
        );
        state.events.push(GraphEvent::Created { graph: id.clone() });
        id
    }

    /// Fetch a graph snapshot plus its persistence revision.
    #[must_use]
    pub fn get(&self, graph: &str) -> Option<(TaskGraph, u64)> {
        self.state
            .lock()
            .expect("graph lock")
            .graphs
            .get(graph)
            .map(|versioned| (versioned.graph.clone(), versioned.revision))
    }

    /// Add a node. Rationale length is enforced at write (v5.1).
    pub fn add_node(
        &self,
        graph: &str,
        primitive: mm_primitive_core::PrimitiveId,
        request: String,
        need_id: String,
        routing_index: u32,
        rationale: String,
    ) -> Result<NodeId, GraphValidationError> {
        if rationale.chars().count() > self.config.rationale_max_chars {
            return Err(GraphValidationError::RationaleTooLong(
                "new".into(),
                rationale.chars().count(),
                self.config.rationale_max_chars,
            ));
        }
        let mut state = self.state.lock().expect("graph lock");
        let versioned = state
            .graphs
            .get_mut(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        if versioned.graph.nodes.len() >= self.config.max_nodes {
            return Err(GraphValidationError::TooManyNodes(
                versioned.graph.nodes.len() + 1,
                self.config.max_nodes,
            ));
        }
        let node = NodeId::new();
        versioned.graph.nodes.insert(
            node,
            Activation {
                node,
                primitive,
                request,
                state: ActivationState::Proposed,
                need_id,
                routing_index,
                rationale,
                attempt: 0,
                requested_timeout_ms: None,
            },
        );
        versioned.revision += 1;
        state.events.push(GraphEvent::Edited {
            graph: graph.into(),
            detail: format!("add-node {}", node.0),
        });
        Ok(node)
    }

    /// Add an edge (`channels` selects carried data vs message-only).
    pub fn add_edge(
        &self,
        graph: &str,
        from: NodeId,
        to: NodeId,
        channels: ChannelSet,
    ) -> Result<(), GraphValidationError> {
        let mut state = self.state.lock().expect("graph lock");
        let versioned = state
            .graphs
            .get_mut(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        if !versioned.graph.nodes.contains_key(&from) {
            return Err(GraphValidationError::UnknownNode(from.0.to_string()));
        }
        if !versioned.graph.nodes.contains_key(&to) {
            return Err(GraphValidationError::UnknownNode(to.0.to_string()));
        }
        if from == to {
            return Err(GraphValidationError::SelfEdge(from.0.to_string()));
        }
        versioned
            .graph
            .edges
            .push(Dependency { from, to, channels });
        versioned.revision += 1;
        state.events.push(GraphEvent::Edited {
            graph: graph.into(),
            detail: format!("add-edge {}->{}", from.0, to.0),
        });
        Ok(())
    }

    /// Rewrite a node's localized request (revision path (a)).
    pub fn set_request(
        &self,
        graph: &str,
        node: NodeId,
        request: String,
    ) -> Result<(), GraphValidationError> {
        let mut state = self.state.lock().expect("graph lock");
        let versioned = state
            .graphs
            .get_mut(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        let activation = versioned
            .graph
            .nodes
            .get_mut(&node)
            .ok_or_else(|| GraphValidationError::UnknownNode(node.0.to_string()))?;
        activation.request = request;
        versioned.revision += 1;
        state.events.push(GraphEvent::Edited {
            graph: graph.into(),
            detail: format!("set-request {}", node.0),
        });
        Ok(())
    }

    /// Record a model-requested per-node timeout (Freehand §4). The model
    /// decides the budget; the host enforces only the hard max. Returns the
    /// effective clamped value.
    pub fn set_requested_timeout_ms(
        &self,
        graph: &str,
        node: NodeId,
        timeout_ms: u64,
    ) -> Result<u64, GraphValidationError> {
        let mut state = self.state.lock().expect("graph lock");
        let versioned = state
            .graphs
            .get_mut(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        let activation = versioned
            .graph
            .nodes
            .get_mut(&node)
            .ok_or_else(|| GraphValidationError::UnknownNode(node.0.to_string()))?;
        let hard_max = self.config.node_timeout_ms.max(1_000);
        let effective = timeout_ms.clamp(1_000, hard_max);
        activation.requested_timeout_ms = Some(effective);
        versioned.revision += 1;
        state.events.push(GraphEvent::Edited {
            graph: graph.into(),
            detail: format!("set-timeout {} {effective}ms", node.0),
        });
        Ok(effective)
    }

    /// Set a node's lifecycle state (scheduler + revision paths).
    pub fn set_state(
        &self,
        graph: &str,
        node: NodeId,
        state_value: ActivationState,
    ) -> Result<(), GraphValidationError> {
        let mut state = self.state.lock().expect("graph lock");
        let versioned = state
            .graphs
            .get_mut(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        let activation = versioned
            .graph
            .nodes
            .get_mut(&node)
            .ok_or_else(|| GraphValidationError::UnknownNode(node.0.to_string()))?;
        activation.state = state_value;
        versioned.revision += 1;
        Ok(())
    }

    /// Bump a node's attempt counter; returns the new count.
    pub fn bump_attempt(&self, graph: &str, node: NodeId) -> Result<u32, GraphValidationError> {
        let mut state = self.state.lock().expect("graph lock");
        let versioned = state
            .graphs
            .get_mut(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        let activation = versioned
            .graph
            .nodes
            .get_mut(&node)
            .ok_or_else(|| GraphValidationError::UnknownNode(node.0.to_string()))?;
        activation.attempt += 1;
        versioned.revision += 1;
        Ok(activation.attempt)
    }

    /// Bump the graph's revision round (Eq. 6 `C_{t+1}` merge marker).
    pub fn bump_revision_round(&self, graph: &str) -> Result<u32, GraphValidationError> {
        let mut state = self.state.lock().expect("graph lock");
        let versioned = state
            .graphs
            .get_mut(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        versioned.graph.revision_round += 1;
        versioned.revision += 1;
        Ok(versioned.graph.revision_round)
    }

    /// Record a revision event.
    pub fn record_revision(
        &self,
        graph: &str,
        revision_round: u32,
        revised: usize,
        preserved: usize,
    ) {
        self.state
            .lock()
            .expect("graph lock")
            .events
            .push(GraphEvent::Revision {
                graph: graph.into(),
                revision_round,
                revised,
                preserved,
            });
    }

    /// Record a round event.
    pub fn record_round(&self, graph: &str, round: u32, nodes_run: usize) {
        self.state
            .lock()
            .expect("graph lock")
            .events
            .push(GraphEvent::Round {
                graph: graph.into(),
                round,
                nodes_run,
            });
    }

    /// Record demand counters (P5 design 8; Q10 reads these back).
    pub fn record_demand(&self, graph: &str, needs: u32, routings: u32, activations: u32) {
        self.state
            .lock()
            .expect("graph lock")
            .events
            .push(GraphEvent::Demand {
                graph: graph.into(),
                needs,
                routings,
                activations,
            });
    }

    /// Abandon: scheduling stops, artifacts stay readable (P5 design 7).
    pub fn abandon(&self, graph: &str) -> Result<(), GraphValidationError> {
        let mut state = self.state.lock().expect("graph lock");
        let versioned = state
            .graphs
            .get_mut(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        for activation in versioned.graph.nodes.values_mut() {
            if !matches!(activation.state, ActivationState::Done) {
                activation.state = ActivationState::Abandoned;
            }
        }
        versioned.revision += 1;
        state.events.push(GraphEvent::Abandoned {
            graph: graph.into(),
        });
        Ok(())
    }

    /// Validate for scheduling (`checkpoint=false`) or checkpoint
    /// (`checkpoint=true`: rationales enforced, v5.1).
    pub fn validate(
        &self,
        graph: &str,
        checkpoint: bool,
    ) -> Result<ValidationReport, GraphValidationError> {
        let snapshot = self
            .get(graph)
            .ok_or_else(|| GraphValidationError::UnknownNode(graph.into()))?;
        let report = validate_graph(&snapshot.0, &self.config, checkpoint)?;
        self.state
            .lock()
            .expect("graph lock")
            .events
            .push(GraphEvent::Validated {
                graph: graph.into(),
                checkpoint,
            });
        Ok(report)
    }

    /// Persist to `graph.json` (projection; the store is authority).
    /// `expected_revision` refuses stale writers (concurrent-edit guard).
    pub fn save_json(
        &self,
        graph: &str,
        path: &std::path::Path,
        expected_revision: u64,
    ) -> Result<u64, GraphPersistError> {
        let (snapshot, revision) = self
            .get(graph)
            .ok_or_else(|| GraphPersistError::Unknown(graph.into()))?;
        if revision != expected_revision {
            return Err(GraphPersistError::Conflict {
                expected: expected_revision,
                actual: revision,
            });
        }
        let text = serde_json::to_string_pretty(&snapshot)
            .map_err(|error| GraphPersistError::Io(error.to_string()))?;
        std::fs::write(path, text).map_err(|error| GraphPersistError::Io(error.to_string()))?;
        Ok(revision)
    }

    /// Load a `graph.json` projection (graph resume: identical decisions).
    pub fn load_json(path: &std::path::Path) -> Result<TaskGraph, GraphPersistError> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| GraphPersistError::Io(error.to_string()))?;
        serde_json::from_str(&text).map_err(|error| GraphPersistError::Io(error.to_string()))
    }

    /// Replace a stored graph wholesale (resume path), bumping revision.
    pub fn restore(&self, snapshot: TaskGraph) -> String {
        let id = snapshot.id.clone();
        let mut state = self.state.lock().expect("graph lock");
        let revision = state
            .graphs
            .get(&id)
            .map_or(0, |versioned| versioned.revision + 1);
        state.graphs.insert(
            id.clone(),
            VersionedGraph {
                graph: snapshot,
                revision,
            },
        );
        state.events.push(GraphEvent::Edited {
            graph: id.clone(),
            detail: "restore".into(),
        });
        id
    }
}

/// Persistence failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphPersistError {
    /// Unknown graph.
    #[error("unknown graph: {0}")]
    Unknown(String),
    /// Stale writer: the graph moved under this save.
    #[error("concurrent edit: expected revision {expected}, actual {actual} (reload and merge)")]
    Conflict {
        /// Revision the writer saw.
        expected: u64,
        /// Current revision.
        actual: u64,
    },
    /// Filesystem/JSON failure.
    #[error("graph.json io: {0}")]
    Io(String),
}

/// Pure graph validation (also used on restored snapshots).
pub fn validate_graph(
    graph: &TaskGraph,
    config: &GraphConfig,
    checkpoint: bool,
) -> Result<ValidationReport, GraphValidationError> {
    if graph.nodes.len() > config.max_nodes {
        return Err(GraphValidationError::TooManyNodes(
            graph.nodes.len(),
            config.max_nodes,
        ));
    }
    for edge in &graph.edges {
        if !graph.nodes.contains_key(&edge.from) {
            return Err(GraphValidationError::UnknownNode(edge.from.0.to_string()));
        }
        if !graph.nodes.contains_key(&edge.to) {
            return Err(GraphValidationError::UnknownNode(edge.to.0.to_string()));
        }
        if edge.from == edge.to {
            return Err(GraphValidationError::SelfEdge(edge.from.0.to_string()));
        }
    }
    // Blocking (data) cycle with the SCC path — NC14.
    if let Some(path) = data_cycle_path(graph) {
        return Err(GraphValidationError::Cycle(path));
    }
    // Entry points: nodes with no incoming data edges.
    let mut has_incoming: HashSet<NodeId> = HashSet::new();
    for edge in &graph.edges {
        if edge.channels.result || edge.channels.requirement {
            has_incoming.insert(edge.to);
        }
    }
    let entries: Vec<NodeId> = graph
        .nodes
        .keys()
        .filter(|node| !has_incoming.contains(node))
        .copied()
        .collect();
    if config.requires_entry_point && entries.is_empty() && !graph.nodes.is_empty() {
        return Err(GraphValidationError::NoEntryPoint);
    }
    // Reachability from entries over data edges.
    let mut reached: HashSet<NodeId> = entries.iter().copied().collect();
    let mut frontier = entries.clone();
    while let Some(node) = frontier.pop() {
        for edge in &graph.edges {
            if edge.from == node
                && (edge.channels.result || edge.channels.requirement)
                && reached.insert(edge.to)
            {
                frontier.push(edge.to);
            }
        }
    }
    let mut unreachable: Vec<String> = graph
        .nodes
        .keys()
        .filter(|node| !reached.contains(node))
        .map(|node| node.0.to_string())
        .collect();
    unreachable.sort();
    if let Some(first) = unreachable.into_iter().next() {
        return Err(GraphValidationError::Unreachable(first));
    }
    // Termination: at least one sink (no outgoing data) — the round bound
    // (`max_rounds`) is the backstop, not the plan.
    if !graph.nodes.is_empty() {
        let sinks = graph
            .nodes
            .keys()
            .filter(|node| {
                !graph.edges.iter().any(|edge| {
                    edge.from == **node && (edge.channels.result || edge.channels.requirement)
                })
            })
            .count();
        if sinks == 0 {
            return Err(GraphValidationError::NoTermination);
        }
    }
    for activation in graph.nodes.values() {
        if activation.attempt > config.max_attempts_per_node {
            return Err(GraphValidationError::AttemptLimit(
                activation.node.0.to_string(),
                activation.attempt,
                config.max_attempts_per_node,
            ));
        }
        if checkpoint && !matches!(activation.state, ActivationState::Proposed) {
            if activation.rationale.trim().is_empty() {
                return Err(GraphValidationError::EmptyRationale(
                    activation.node.0.to_string(),
                ));
            }
            let len = activation.rationale.chars().count();
            if len > config.rationale_max_chars {
                return Err(GraphValidationError::RationaleTooLong(
                    activation.node.0.to_string(),
                    len,
                    config.rationale_max_chars,
                ));
            }
        }
    }
    Ok(ValidationReport {
        nodes: graph.nodes.len(),
        edges: graph.edges.len(),
        plan: schedule_plan(graph),
        checkpoint,
    })
}

/// Topological execution plan: one entry per round of ready sets.
#[must_use]
pub fn schedule_plan(graph: &TaskGraph) -> Vec<Vec<String>> {
    let mut done: HashSet<NodeId> = HashSet::new();
    let mut rounds = Vec::new();
    while done.len() < graph.nodes.len() {
        let mut ready: Vec<NodeId> = graph
            .nodes
            .keys()
            .filter(|node| {
                !done.contains(node)
                    && graph.edges.iter().all(|edge| {
                        !(edge.to == **node
                            && (edge.channels.result || edge.channels.requirement)
                            && !done.contains(&edge.from))
                    })
            })
            .copied()
            .collect();
        if ready.is_empty() {
            break;
        }
        ready.sort();
        for node in &ready {
            done.insert(*node);
        }
        rounds.push(ready.iter().map(|node| node.0.to_string()).collect());
    }
    rounds
}

/// Data-cycle path (SCC over blocking channels), message-only exempt.
fn data_cycle_path(graph: &TaskGraph) -> Option<String> {
    let mut adj: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for edge in &graph.edges {
        if edge.channels.result || edge.channels.requirement {
            adj.entry(edge.from).or_default().push(edge.to);
        }
    }
    let mut stack: Vec<NodeId> = Vec::new();
    let mut on_stack: HashSet<NodeId> = HashSet::new();
    let mut done: HashSet<NodeId> = HashSet::new();
    fn visit(
        node: NodeId,
        adj: &HashMap<NodeId, Vec<NodeId>>,
        stack: &mut Vec<NodeId>,
        on_stack: &mut HashSet<NodeId>,
        done: &mut HashSet<NodeId>,
    ) -> Option<String> {
        if done.contains(&node) {
            return None;
        }
        if !on_stack.insert(node) {
            let start = stack.iter().position(|member| *member == node).unwrap_or(0);
            let mut path: Vec<String> = stack[start..]
                .iter()
                .map(|member| member.0.to_string())
                .collect();
            path.push(node.0.to_string());
            return Some(path.join(" -> "));
        }
        stack.push(node);
        if let Some(next) = adj.get(&node) {
            for target in next {
                if let Some(path) = visit(*target, adj, stack, on_stack, done) {
                    return Some(path);
                }
            }
        }
        stack.pop();
        on_stack.remove(&node);
        done.insert(node);
        None
    }
    let mut nodes: Vec<NodeId> = graph.nodes.keys().copied().collect();
    nodes.sort();
    for node in nodes {
        if let Some(path) = visit(node, &adj, &mut stack, &mut on_stack, &mut done) {
            return Some(path);
        }
    }
    None
}
