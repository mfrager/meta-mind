//! Round scheduler: topological execution with bounded parallelism.
//!
//! Nodes with satisfied data dependencies run concurrently (bounded by
//! `max_parallel`); message-only edges never block completion. One
//! execution per session at a time (P5 runtime increment: graph-parallel
//! nodes call services, not the shell — no interleaved commands in one
//! session). Artifact writes are staged, then committed under per-artifact
//! locks. At round end the caller verifies; the scheduler never invents a
//! verdict.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use mm_primitive_core::{
    ActivationState, InvocationBudget, NodeId, PrimitiveMessage, PrimitiveOutput, TaskId,
};
use tokio_util::sync::CancellationToken;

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
    /// Inbound messages drained for this node's primitive.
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
    /// Session per node (one execution per session at a time).
    pub session_for: &'a dyn Fn(NodeId) -> String,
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
        // Ready: Proposed/Scheduled with every data-predecessor Done.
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
        let timeout = std::time::Duration::from_millis(store.config().node_timeout_ms);
        let mut outputs: BTreeMap<NodeId, PrimitiveOutput> = BTreeMap::new();
        let mut staged: BTreeMap<NodeId, Vec<mm_primitive_core::ResourceRef>> = BTreeMap::new();
        let mut messages_sent = 0;
        // One round executes every level: after each batch, completions
        // unblock dependents inside the same round (data via predecessor
        // outputs, requirements via the bus drain per node).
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
                .filter(|node| {
                    // Skip nodes finished earlier in this round (the store
                    // snapshot predates the round).
                    !outputs.contains_key(node)
                })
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
            let batch_futs = batch.into_iter().map(|node| {
                let activation = snapshot.nodes.get(&node).expect("ready node").clone();
                let inbound = bus.drain_for(&activation.primitive);
                // Predecessor outputs travel the result channel directly.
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
                store
                    .bump_attempt(graph, node)
                    .map_err(ScheduleError::Validation)?;
                // One execution per session: the guard is held across the
                // whole node execution (P5 runtime increment).
                let guard = self.session_lock(&session_for(node));
                let executor = Arc::clone(executor);
                Ok::<_, ScheduleError>(async move {
                    let _held = guard.lock().await;
                    let output = tokio::time::timeout(timeout, executor.execute(&activation, ctx))
                        .await
                        .unwrap_or_else(|_| timeout_output(&activation));
                    drop(_held);
                    (node, output)
                })
            });
            let mut batch_futs: Vec<_> = batch_futs.collect::<Result<_, _>>()?;
            // Same-round progress: completions unblock dependents whose
            // data arrived via already-drained messages.
            let batch_outputs = futures::future::join_all(batch_futs.drain(..)).await;
            for (node, output) in batch_outputs {
                for message in &output.messages {
                    if bus.send(message.clone()).is_ok() {
                        messages_sent += 1;
                    }
                }
                staged.insert(node, output.artifacts.clone());
                store
                    .set_state(graph, node, ActivationState::Done)
                    .map_err(ScheduleError::Validation)?;
                done.insert(node);
                outputs.insert(node, output);
            }
        }
        store.record_round(graph, round, outputs.len());
        Ok(RoundOutcome {
            round,
            outputs,
            messages_sent,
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
        session_for: &dyn Fn(NodeId) -> String,
        budget: InvocationBudget,
        cancellation: CancellationToken,
    ) -> Result<RunOutcome, ScheduleError> {
        let max_rounds = store.config().max_rounds;
        let mut outcome = RunOutcome::default();
        for round in 0..max_rounds {
            if cancellation.is_cancelled() {
                return Err(ScheduleError::Cancelled);
            }
            let round_outcome = self
                .run_round(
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
                )
                .await?;
            if round_outcome.outputs.is_empty() {
                break;
            }
            outcome.rounds += 1;
            outcome.outputs.extend(round_outcome.outputs);
        }
        // Commit: lock each artifact key while recording the commit.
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
            // Distinguish deadlock (message-only blockage) from the bound.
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
    }
}
