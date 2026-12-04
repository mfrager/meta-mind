//! Selective revision (Eq. 6, O9): apply `φ_t`, preserve the rest.
//!
//! The manager merges verification guidance into context and changes only
//! what `φ_t` implicates: rewrite a localized request (`Replan`),
//! re-activate with new context (`Reactivate`), activate newly implicated
//! primitives (`ActivateNew`), drop dead nodes, reframe for navigation,
//! escalate to a human. Unaffected nodes and artifacts keep their state
//! and hashes; the ledger records `PRESERVED | REVISED | RE-RUN` per node.
//! Attempts to change acceptance criteria are refused (O8/O13).

use std::collections::HashMap;

use mm_primitive_core::{ActivationState, NodeId, RevisionGuidance, TaskId};

use crate::graph::{GraphStore, GraphValidationError};

/// Per-node revision disposition.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NodeDisposition {
    /// Untouched: state and request hash-identical.
    Preserved,
    /// Request or context changed.
    Revised,
    /// Reset to `Scheduled` with a bumped attempt.
    ReRun,
}

/// Revision ledger (Phase 12b consumes this shape).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RevisionLedger {
    /// Graph revised.
    pub graph: String,
    /// New revision round (`C_{t+1}`).
    pub revision_round: u32,
    /// Per-node disposition.
    pub nodes: Vec<(String, NodeDisposition)>,
    /// Needs that need a human answer (no changes made for them).
    pub clarification: Vec<String>,
    /// Escalated targets (no changes made for them).
    pub escalated: Vec<String>,
}

/// Revision failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RevisionError {
    /// Unknown graph.
    #[error("unknown graph: {0}")]
    Unknown(String),
    /// Graph error.
    #[error(transparent)]
    Graph(#[from] GraphValidationError),
    /// Revision budget `B` exhausted.
    #[error("revision budget exhausted: round {0} > {1}")]
    BudgetExhausted(u32, u32),
    /// Acceptance criteria are immutable: guidance naming them is refused.
    #[error("criteria immutable: refusing to change verification criteria ({0})")]
    CriteriaImmutable(String),
    /// Guidance names no node and no primitive the graph can use.
    #[error("unroutable guidance: {0}")]
    Unroutable(String),
}

/// Guidance action names the manager applies (P4 `GuidanceAction` set).
const KNOWN_ACTIONS: &[&str] = &[
    "Replan",
    "Rebind",
    "Reactivate",
    "ActivateNew",
    "RequestClarification",
    "Escalate",
];

/// Selective revision manager over one store.
#[derive(Debug)]
pub struct RevisionManager {
    budget: u32,
}

impl RevisionManager {
    /// Manager with revision budget `B` (default 3).
    #[must_use]
    pub fn new(budget: u32) -> Self {
        Self { budget }
    }

    /// Apply one report's guidance to `graph`. Only implicated nodes
    /// change; everything else is preserved by hash-identical state.
    pub fn apply(
        &self,
        store: &GraphStore,
        graph: &str,
        task: TaskId,
        guidance: &[RevisionGuidance],
    ) -> Result<RevisionLedger, RevisionError> {
        let (snapshot, _) = store
            .get(graph)
            .ok_or_else(|| RevisionError::Unknown(graph.into()))?;
        if snapshot.task_id != task {
            return Err(RevisionError::Unknown(format!(
                "{graph} is not task {}",
                task
            )));
        }
        // Criteria changes are refused before anything mutates.
        for item in guidance {
            if !KNOWN_ACTIONS.contains(&item.action.as_str()) {
                return Err(RevisionError::CriteriaImmutable(item.action.clone()));
            }
        }
        let next_round = snapshot.revision_round + 1;
        if next_round > self.budget && !guidance.is_empty() {
            return Err(RevisionError::BudgetExhausted(next_round, self.budget));
        }
        let by_primitive: HashMap<String, NodeId> = snapshot
            .nodes
            .values()
            .map(|activation| (activation.primitive.as_string(), activation.node))
            .collect();
        let mut dispositions: HashMap<NodeId, NodeDisposition> = snapshot
            .nodes
            .keys()
            .map(|node| (*node, NodeDisposition::Preserved))
            .collect();
        let mut clarification = Vec::new();
        let mut escalated = Vec::new();
        for item in guidance {
            match item.action.as_str() {
                "RequestClarification" => {
                    clarification.extend(item.targets.iter().cloned());
                }
                "Escalate" => {
                    escalated.extend(item.targets.iter().cloned());
                }
                "Replan" | "Rebind" => {
                    // Rewrite the localized request of each implicated node
                    // (revision path (a)); unknown targets route to new
                    // activation below.
                    let mut routed = false;
                    for target in &item.targets {
                        if let Some(node) = by_primitive.get(target) {
                            let current = snapshot
                                .nodes
                                .get(node)
                                .expect("indexed node")
                                .request
                                .clone();
                            store.set_request(
                                graph,
                                *node,
                                format!("{current} [revise: {}]", item.rationale),
                            )?;
                            dispositions.insert(*node, NodeDisposition::Revised);
                            routed = true;
                        }
                    }
                    if !routed {
                        return Err(RevisionError::Unroutable(item.targets.join(",")));
                    }
                }
                "Reactivate" => {
                    let mut routed = false;
                    for target in &item.targets {
                        if let Some(node) = by_primitive.get(target) {
                            store.set_state(graph, *node, ActivationState::Scheduled)?;
                            store.bump_attempt(graph, *node)?;
                            dispositions.insert(*node, NodeDisposition::ReRun);
                            routed = true;
                        }
                    }
                    if !routed {
                        return Err(RevisionError::Unroutable(item.targets.join(",")));
                    }
                }
                "ActivateNew" => {
                    for target in &item.targets {
                        let primitive: mm_primitive_core::PrimitiveId = target
                            .parse()
                            .map_err(|_| RevisionError::Unroutable(target.clone()))?;
                        store.add_node(
                            graph,
                            primitive,
                            format!("follow-up: {}", item.rationale),
                            format!("need:followup:{next_round}"),
                            0,
                            item.rationale.chars().take(280).collect(),
                        )?;
                    }
                }
                _ => {
                    return Err(RevisionError::CriteriaImmutable(item.action.clone()));
                }
            }
        }
        let revision_round = store.bump_revision_round(graph)?;
        let mut nodes: Vec<(String, NodeDisposition)> = dispositions
            .into_iter()
            .map(|(node, disposition)| (node.0.to_string(), disposition))
            .collect();
        nodes.sort_by(|a, b| a.0.cmp(&b.0));
        // Newly activated nodes join the ledger as revised work.
        let (fresh, _) = store
            .get(graph)
            .ok_or_else(|| RevisionError::Unknown(graph.into()))?;
        for node in fresh.nodes.keys() {
            if !nodes.iter().any(|(id, _)| id == &node.0.to_string()) {
                nodes.push((node.0.to_string(), NodeDisposition::Revised));
            }
        }
        nodes.sort_by(|a, b| a.0.cmp(&b.0));
        let revised = nodes
            .iter()
            .filter(|(_, disposition)| !matches!(disposition, NodeDisposition::Preserved))
            .count();
        let preserved = nodes.len().saturating_sub(revised);
        store.record_revision(graph, revision_round, revised, preserved);
        Ok(RevisionLedger {
            graph: graph.into(),
            revision_round,
            nodes,
            clarification,
            escalated,
        })
    }
}
