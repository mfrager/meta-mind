//! Round scheduler: topological execution with bounded parallelism.
//!
//! Nodes with satisfied data dependencies run concurrently (bounded by
//! `max_parallel`); message-only edges never block completion. One
//! execution per session at a time (P5 runtime increment: graph-parallel
//! nodes call services, not the shell — no interleaved commands in one
//! session). Artifact writes are staged, then committed under per-artifact
//! locks. At round end the caller verifies; the scheduler never invents a
//! verdict.
//!
//! Phase 1 visualizer emission lives in the `*_with_sink` variants:
//! `primitive.node_started` fires synchronously with the `Running`
//! transition, `primitive.edge_traffic` fires per routed message resolved
//! to a consumer node, and `primitive.node_finished` fires with the
//! terminal status. The plain `run_round` / `run_to_completion` wrappers
//! delegate with a null sink, so existing behavior is unchanged.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use mm_primitive_core::{
    ActivationState, InvocationBudget, NodeId, PrimitiveMessage, PrimitiveOutput, TaskId,
};
use tokio_util::sync::CancellationToken;

use crate::events::{self, EventSink, NodeFinishedStatus, NullSink};
use crate::graph::{GraphStore, GraphValidationError};

/// Context handed to one node (§4 P5 design 5).
#[derive(Debug, Clone)]
pub struct NodeContext {
    /// Task under execution.
    pub task: TaskId,
    /// Round number (0-based within a run).
    pub round: u32,
    /// Data-predecessor outputs (result channel).
    pub predecessors: BTreeMap<NodeId, PrimitiveOutput>,
    /// Inbound messages for this node: its targeted queue plus
    /// primitive-keyed mail correlated to its incoming senders (Phase 2:
    /// node-scoped drain, never another node's mail).
    pub inbound: Vec<PrimitiveMessage>,
    /// Invocation budget for this node.
    pub budget: InvocationBudget,
    /// Execution session (one command at a time per session).
    pub session: String,
    /// Run cancellation.
    pub cancellation: CancellationToken,
}

/// Arguments for one round (bundled: the scheduler takes no positional
/// sprawl).
pub struct RoundArgs<'a> {
    /// Graph id.
    pub graph: &'a str,
    /// Round number (0-based within a run).
    pub round: u32,
    /// Node execution service.
    pub executor: &'a std::sync::Arc<dyn NodeExecutor>,
    /// Directed-message bus.
    pub bus: &'a mm_primitive_messaging::MessageBus,
    /// Session per node (one execution per session at a time). `Send + Sync`
    /// so scheduler futures stay `Send` on multi-thread runtimes.
    pub session_for: &'a (dyn Fn(NodeId) -> String + Send + Sync),
    /// Invocation budget for every node this round.
    pub budget: InvocationBudget,
    /// Run cancellation.
    pub cancellation: CancellationToken,
}

/// Node execution service. Frames bind real executors (P6+); tests bind
/// fixtures. The scheduler never shells out by itself.
#[async_trait::async_trait]
pub trait NodeExecutor: Send + Sync {
    /// Execute one activation inside `ctx`.
    async fn execute(
        &self,
        activation: &mm_primitive_core::Activation,
        ctx: NodeContext,
    ) -> PrimitiveOutput;
}

/// One round's outcome.
#[derive(Debug, Clone, Default)]
pub struct RoundOutcome {
    /// Round number.
    pub round: u32,
    /// Per-node outputs.
    pub outputs: BTreeMap<NodeId, PrimitiveOutput>,
    /// Messages routed through the bus this round.
    pub messages_sent: usize,
    /// Messages dropped at send time with a structured trace record
    /// (Phase 2: no consumer node, or recipient already finished — never
    /// silently lost, never queued for a later unrelated node).
    pub dead_letters: usize,
    /// Staged artifact refs per node (committed after the round).
    pub staged: BTreeMap<NodeId, Vec<mm_primitive_core::ResourceRef>>,
}

/// Whole-run outcome.
#[derive(Debug, Clone, Default)]
pub struct RunOutcome {
    /// Rounds executed.
    pub rounds: u32,
    /// Every node output by node.
    pub outputs: BTreeMap<NodeId, PrimitiveOutput>,
    /// Committed artifact refs per node.
    pub committed: BTreeMap<NodeId, Vec<mm_primitive_core::ResourceRef>>,
}

/// Scheduler failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScheduleError {
    /// Graph invalid for scheduling.
    #[error(transparent)]
    Validation(#[from] GraphValidationError),
    /// Unknown graph.
    #[error("unknown graph: {0}")]
    Unknown(String),
    /// Remaining nodes all blocked on message-only edges.
    #[error("deadlock: {0} node(s) blocked on message-only edges")]
    Deadlock(usize),
    /// Round bound hit with work remaining.
    #[error("round bound: {0} node(s) unfinished after {1} rounds")]
    RoundBound(usize, u32),
    /// Cancelled.
    #[error("cancelled")]
    Cancelled,
}

/// Per-artifact commit locks (staged writes commit without conflicts).
#[derive(Debug, Default)]
pub struct ArtifactLockSet {
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl ArtifactLockSet {
    /// Empty set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Lock one artifact key for commit.
    pub fn lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks
            .lock()
            .expect("artifact lock")
            .entry(key.into())
            .or_default()
            .clone()
    }
}

/// Topological round scheduler.
#[derive(Debug, Default)]
pub struct Scheduler {
    sessions: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    artifacts: ArtifactLockSet,
}

impl Scheduler {
    /// Empty scheduler.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Session mutex (one execution per session at a time).
    fn session_lock(&self, session: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.sessions
            .lock()
            .expect("session lock")
            .entry(session.into())
            .or_default()
            .clone()
    }

    /// Run one round: execute every level (levels unblock inside the same
    /// round), route messages, stage artifacts. Returns the round outcome;
    /// verification is the caller. An empty outcome means nothing was ready.
    pub async fn run_round(
        &self,
        store: &GraphStore,
        args: RoundArgs<'_>,
    ) -> Result<RoundOutcome, ScheduleError> {
        self.run_round_with_sink(store, args, &NullSink).await
    }

    /// Round execution with `primitive.*` visualizer emission.
    pub async fn run_round_with_sink(
        &self,
        store: &GraphStore,
        args: RoundArgs<'_>,
        sink: &dyn EventSink,
    ) -> Result<RoundOutcome, ScheduleError> {
        let RoundArgs {
            graph,
            round,
            executor,
            bus,
            session_for,
            budget,
            cancellation,
        } = args;
        let (snapshot, _) = store
            .get(graph)
            .ok_or_else(|| ScheduleError::Unknown(graph.into()))?;
        store.validate(graph, false)?;
        if cancellation.is_cancelled() {
            return Err(ScheduleError::Cancelled);
        }
        let mut primitive_nodes: HashMap<String, Vec<NodeId>> = HashMap::new();
        for activation in snapshot.nodes.values() {
            primitive_nodes
                .entry(activation.primitive.as_string())
                .or_default()
                .push(activation.node);
        }
        for nodes in primitive_nodes.values_mut() {
            nodes.sort();
        }
        // Incoming senders per node over every edge kind (Phase 2: the
        // drain allow-list. Data predecessors are a subset; message-only
        // edges count too, anything else is not this node's mail).
        let mut incoming: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for edge in &snapshot.edges {
            incoming.entry(edge.to).or_default().push(edge.from);
        }
        // Stale-mail sweep (Phase 2 `delayed_delivery` backstop): mail
        // older than the previous round can only resurface as unrelated
        // inbound, so it is dropped before any drain.
        for activation in snapshot.nodes.values() {
            let dropped = bus.drop_stale_for(&activation.primitive, round);
            if dropped > 0 {
                tracing::warn!(
                    graph = graph,
                    primitive = activation.primitive.as_string(),
                    round = round,
                    dropped = dropped,
                    "dropped stale queued mail (older than previous round)"
                );
            }
        }
        let mut predecessors: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for edge in &snapshot.edges {
            if edge.channels.result || edge.channels.requirement {
                predecessors.entry(edge.to).or_default().push(edge.from);
            }
        }
        let initial_done: Vec<NodeId> = snapshot
            .nodes
            .values()
            .filter(|activation| matches!(activation.state, ActivationState::Done))
            .map(|activation| activation.node)
            .collect();
        let parallel = store.config().max_parallel.max(1);
        let host_max_ms = store.config().node_timeout_ms;
        let mut outputs: BTreeMap<NodeId, PrimitiveOutput> = BTreeMap::new();
        let mut staged: BTreeMap<NodeId, Vec<mm_primitive_core::ResourceRef>> = BTreeMap::new();
        let mut messages_sent = 0;
        let mut dead_letters = 0;
        let mut done: std::collections::HashSet<NodeId> = initial_done.into_iter().collect();
        let mut first = true;
        loop {
            if cancellation.is_cancelled() {
                return Err(ScheduleError::Cancelled);
            }
            let mut pending: Vec<NodeId> = snapshot
                .nodes
                .values()
                .filter(|activation| {
                    matches!(
                        activation.state,
                        ActivationState::Proposed | ActivationState::Scheduled
                    ) && predecessors
                        .get(&activation.node)
                        .is_none_or(|deps| deps.iter().all(|dep| done.contains(dep)))
                })
                .map(|activation| activation.node)
                .filter(|node| !outputs.contains_key(node))
                .collect();
            pending.sort();
            if pending.is_empty() {
                if first {
                    return Ok(RoundOutcome {
                        round,
                        ..RoundOutcome::default()
                    });
                }
                break;
            }
            first = false;
            let batch: Vec<NodeId> = pending.drain(..pending.len().min(parallel)).collect();
            // Emit node_started synchronously with Running + attempt bump.
            // Node identity for the drain: data predecessors plus every
            // other incoming sender; broadcast (uncorrelated) mail passes
            // the bus filter on its own.
            let mut batch_meta: HashMap<NodeId, (u32, String, String)> = HashMap::new();
            let batch_futs = batch.into_iter().map(|node| {
                let activation = snapshot.nodes.get(&node).expect("ready node").clone();
                let allowed: Vec<NodeId> = incoming.get(&node).cloned().unwrap_or_default();
                let inbound = bus.drain_for_node(&activation.primitive, &node, &allowed);
                let mut pred_outputs = BTreeMap::new();
                if let Some(deps) = predecessors.get(&node) {
                    for dep in deps {
                        if let Some(output) = outputs.get(dep) {
                            pred_outputs.insert(*dep, output.clone());
                        }
                    }
                }
                let ctx = NodeContext {
                    task: snapshot.task_id,
                    round,
                    predecessors: pred_outputs,
                    inbound,
                    budget: budget.clone(),
                    session: session_for(node),
                    cancellation: cancellation.clone(),
                };
                store
                    .set_state(graph, node, ActivationState::Running)
                    .map_err(ScheduleError::Validation)?;
                let attempt = store
                    .bump_attempt(graph, node)
                    .map_err(ScheduleError::Validation)?;
                // Model-chosen per-node timeout (Freehand §4): the stored
                // request applies; the host max caps it. Absent means host
                // default. `snapshot` is stale by at most one round.
                let node_timeout = std::time::Duration::from_millis(
                    activation
                        .requested_timeout_ms
                        .map(|ms| ms.min(host_max_ms))
                        .unwrap_or(host_max_ms),
                );
                batch_meta.insert(
                    node,
                    (
                        attempt,
                        activation.primitive.as_string(),
                        activation.request.clone(),
                    ),
                );
                sink.record(
                    mm_agentstream::EventType::PrimitiveNodeStarted,
                    "primitive.runtime",
                    events::node_started_data(
                        graph,
                        &events::node_str(&node),
                        &activation.primitive.as_string(),
                        None,
                        &activation.request,
                        &activation.need_id,
                        &activation.rationale,
                        attempt,
                    ),
                );
                let guard = self.session_lock(&session_for(node));
                let executor = Arc::clone(executor);
                Ok::<_, ScheduleError>(async move {
                    let start = std::time::Instant::now();
                    let _held = guard.lock().await;
                    let (timed_out, output) = match tokio::time::timeout(
                        node_timeout,
                        executor.execute(&activation, ctx),
                    )
                    .await
                    {
                        Ok(output) => (false, output),
                        Err(_) => (true, timeout_output(&activation)),
                    };
                    drop(_held);
                    (node, output, start.elapsed().as_millis() as u64, timed_out)
                })
            });
            let mut batch_futs: Vec<_> = batch_futs.collect::<Result<_, _>>()?;
            let batch_outputs = futures::future::join_all(batch_futs.drain(..)).await;
            for (node, output, elapsed_ms, timed_out) in batch_outputs {
                if let Some(requested_ms) = output.requested_timeout_ms {
                    let _ = store.set_requested_timeout_ms(graph, node, requested_ms);
                }
                for message in &output.messages {
                    // Phase 2 §2.2: a result to the sender's own primitive
                    // folds into the sender's own judged artifact
                    // (`output.messages`, shown on its `node_finished` row).
                    // It is never queued and never emits traffic: there is no
                    // `from == to` edge row without a graph edge, and no
                    // self-loop redelivery on a later round.
                    if message.to == output.producer {
                        continue;
                    }
                    // Resolve consumer *nodes*: deliverable means the sender
                    // is among that node's incoming senders (any channel) or
                    // the mail is a broadcast. Anything else — no node runs
                    // the recipient, or none of them reads this sender — is
                    // a dead letter: dropped with a trace record, never
                    // queued for a later unrelated node (Phase 2 §2.3b).
                    let sender = message.correlation;
                    let mut deliverable: Vec<NodeId> = primitive_nodes
                        .get(&message.to.as_string())
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|consumer| {
                            *consumer != node
                                && sender.is_none_or(|from| {
                                    incoming
                                        .get(consumer)
                                        .is_some_and(|senders| senders.contains(&from))
                                })
                                && !matches!(
                                    snapshot.nodes.get(consumer).map(|a| a.state),
                                    Some(ActivationState::Done | ActivationState::Abandoned)
                                )
                        })
                        .collect();
                    deliverable.sort();
                    deliverable.dedup();
                    if deliverable.is_empty() {
                        dead_letters += 1;
                        tracing::warn!(
                            graph = graph,
                            from = events::node_str(&node),
                            to_primitive = message.to.as_string(),
                            message_id = message.id.as_string(),
                            kind = format!("{:?}", message.kind),
                            "dead-letter: no live consumer node for this sender; dropped, not queued"
                        );
                        continue;
                    }
                    for consumer in &deliverable {
                        if bus.send_to_node(message.clone(), consumer).is_ok() {
                            messages_sent += 1;
                            sink.record(
                                mm_agentstream::EventType::PrimitiveEdgeTraffic,
                                "primitive.messaging",
                                events::edge_traffic_data(
                                    graph,
                                    &events::node_str(&node),
                                    &events::node_str(consumer),
                                    message.kind,
                                    &message.id.as_string(),
                                    message_bytes(message),
                                ),
                            );
                        }
                    }
                }
                staged.insert(node, output.artifacts.clone());
                store
                    .set_state(graph, node, ActivationState::Done)
                    .map_err(ScheduleError::Validation)?;
                done.insert(node);
                let (attempt, primitive, _) =
                    batch_meta
                        .get(&node)
                        .cloned()
                        .unwrap_or((0, String::new(), String::new()));
                // Attempt may have been bumped again by revision paths; prefer
                // the live store value when available.
                let attempt = store
                    .get(graph)
                    .and_then(|(snap, _)| snap.nodes.get(&node).map(|a| a.attempt))
                    .unwrap_or(attempt);
                let status = if timed_out {
                    NodeFinishedStatus::Timeout
                } else {
                    NodeFinishedStatus::from_envelope(&output.result)
                };
                let evidence_ids: Vec<String> = output
                    .evidence
                    .iter()
                    .map(|id| id.0.to_string().to_ascii_lowercase())
                    .collect();
                sink.record(
                    mm_agentstream::EventType::PrimitiveNodeFinished,
                    "primitive.runtime",
                    events::node_finished_data(
                        graph,
                        &events::node_str(&node),
                        &primitive,
                        status,
                        attempt,
                        output.summary.as_deref(),
                        &evidence_ids,
                        &output.usage,
                        elapsed_ms,
                        &output.messages,
                    ),
                );
                outputs.insert(node, output);
            }
        }
        store.record_round(graph, round, outputs.len());
        Ok(RoundOutcome {
            round,
            outputs,
            messages_sent,
            dead_letters,
            staged,
        })
    }

    /// Run rounds until every node is `Done`, deadlock, cancellation, or
    /// the round bound. Commits staged artifacts under per-artifact locks.
    pub async fn run_to_completion(
        &self,
        store: &GraphStore,
        graph: &str,
        executor: &Arc<dyn NodeExecutor>,
        bus: &mm_primitive_messaging::MessageBus,
        session_for: &(dyn Fn(NodeId) -> String + Send + Sync),
        budget: InvocationBudget,
        cancellation: CancellationToken,
    ) -> Result<RunOutcome, ScheduleError> {
        self.run_to_completion_with_sink(
            store,
            graph,
            executor,
            bus,
            session_for,
            budget,
            cancellation,
            &NullSink,
        )
        .await
    }

    /// Whole-run execution with `primitive.*` visualizer emission.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_to_completion_with_sink(
        &self,
        store: &GraphStore,
        graph: &str,
        executor: &Arc<dyn NodeExecutor>,
        bus: &mm_primitive_messaging::MessageBus,
        session_for: &(dyn Fn(NodeId) -> String + Send + Sync),
        budget: InvocationBudget,
        cancellation: CancellationToken,
        sink: &dyn EventSink,
    ) -> Result<RunOutcome, ScheduleError> {
        let max_rounds = store.config().max_rounds;
        let mut outcome = RunOutcome::default();
        for round in 0..max_rounds {
            if cancellation.is_cancelled() {
                return Err(ScheduleError::Cancelled);
            }
            let round_outcome = self
                .run_round_with_sink(
                    store,
                    RoundArgs {
                        graph,
                        round,
                        executor,
                        bus,
                        session_for,
                        budget: budget.clone(),
                        cancellation: cancellation.clone(),
                    },
                    sink,
                )
                .await?;
            if round_outcome.outputs.is_empty() {
                break;
            }
            outcome.rounds += 1;
            outcome.outputs.extend(round_outcome.outputs);
        }
        for (node, output) in &outcome.outputs {
            let mut committed = Vec::new();
            for artifact in &output.artifacts {
                let guard = self.artifacts.lock(&artifact.hash);
                let _held = guard.lock().await;
                committed.push(artifact.clone());
                drop(_held);
            }
            outcome.committed.insert(*node, committed);
        }
        let (snapshot, _) = store
            .get(graph)
            .ok_or_else(|| ScheduleError::Unknown(graph.into()))?;
        let unfinished = snapshot
            .nodes
            .values()
            .filter(|activation| {
                matches!(
                    activation.state,
                    ActivationState::Proposed
                        | ActivationState::Scheduled
                        | ActivationState::Running
                )
            })
            .count();
        if unfinished > 0 {
            let data_blocked = snapshot.nodes.values().any(|activation| {
                matches!(
                    activation.state,
                    ActivationState::Proposed
                        | ActivationState::Scheduled
                        | ActivationState::Running
                ) && snapshot.edges.iter().any(|edge| {
                    edge.to == activation.node
                        && (edge.channels.result || edge.channels.requirement)
                        && !matches!(
                            snapshot.nodes.get(&edge.from).map(|dep| dep.state),
                            Some(ActivationState::Done)
                        )
                })
            });
            if !data_blocked {
                return Err(ScheduleError::Deadlock(unfinished));
            }
            return Err(ScheduleError::RoundBound(unfinished, max_rounds));
        }
        Ok(outcome)
    }
}

/// Timeout output: infrastructure, never a verdict.
fn timeout_output(activation: &mm_primitive_core::Activation) -> PrimitiveOutput {
    PrimitiveOutput {
        result: mm_primitive_core::ResultEnvelope::Inconclusive,
        summary: Some("node timeout (infrastructure)".into()),
        messages: vec![],
        artifacts: vec![],
        evidence: vec![],
        usage: mm_primitive_core::UsageRecord::default(),
        session: None,
        producer: activation.primitive,
        evidence_records: vec![],
        requested_timeout_ms: None,
    }
}

fn message_bytes(message: &mm_primitive_core::PrimitiveMessage) -> usize {
    match &message.payload {
        mm_primitive_core::MessagePayload::Text(text) => text.len(),
        mm_primitive_core::MessagePayload::Structured(value) => value.to_string().len(),
        mm_primitive_core::MessagePayload::Artifact(_) => 0,
        mm_primitive_core::MessagePayload::Evidence(_) => 0,
    }
}
