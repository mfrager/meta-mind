//! Incremental composer: need → retrieve → assess → pick → localize.
//!
//! Composition never requires a complete upfront plan (P5 design 3): one
//! unresolved need routes to at most one worker per step, and a need with
//! no covering primitive is left to the harness itself (P5 design 8 is the
//! demand record). `dry_run` validates without scheduling (v5.1 4b): the
//! model inspects and edits before committing.

use mm_primitive_core::{NodeId, PrimitiveId, TaskGraph};

use crate::demand::DemandAudit;
use crate::graph::GraphStore;
use crate::{DemandViolation, GraphConfig};

/// One routed need (the unit of demand).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RoutedNeed {
    /// Need id (`need:<n>`).
    pub need_id: String,
    /// Need text.
    pub need: String,
    /// Routing index within the need.
    pub routing_index: u32,
    /// Chosen primitive, if any.
    pub chosen: Option<PrimitiveId>,
    /// Localized request written to the node, if any.
    pub localized_request: Option<String>,
    /// Rationale (≤280 chars) recorded on the activation.
    pub rationale: String,
}

/// A dry-run proposal: the graph that *would* result, plus demand.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ComposeProposal {
    /// Proposed graph (not stored).
    pub graph: TaskGraph,
    /// Demand audit for the proposal.
    pub demand: DemandAudit,
    /// Needs routed this call.
    pub routed: Vec<RoutedNeed>,
    /// Needs with no covering primitive (left to the harness).
    pub uncovered: Vec<String>,
}

/// Composer failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ComposeError {
    /// Unknown graph.
    #[error("unknown graph: {0}")]
    Unknown(String),
    /// Graph error.
    #[error(transparent)]
    Graph(#[from] crate::graph::GraphValidationError),
    /// Demand bound violated by the proposal.
    #[error(transparent)]
    Demand(#[from] DemandViolation),
    /// Activation budget refused with an explanation (200-node guard).
    #[error("activation budget refused: {0}")]
    BudgetRefused(String),
}

/// Incremental composer over a registry snapshot + discovery.
#[derive(Debug)]
pub struct ComposeHelper {
    config: GraphConfig,
    descriptors: Vec<mm_primitive_core::PrimitiveDescriptor>,
    discovery: mm_primitive_discovery::DiscoveryService,
}

impl ComposeHelper {
    /// Composer over `descriptors` (whole-library assessment escapes the
    /// Prop. 3.3 ceiling; top-`m` bounds the working set).
    #[must_use]
    pub fn new(
        config: GraphConfig,
        descriptors: Vec<mm_primitive_core::PrimitiveDescriptor>,
    ) -> Self {
        let mut discovery = mm_primitive_discovery::DiscoveryService::new();
        discovery.rebuild(descriptors.clone());
        Self {
            config,
            descriptors,
            discovery,
        }
    }

    /// Known descriptors (for edge wiring by tests/callers).
    #[must_use]
    pub fn descriptors(&self) -> &[mm_primitive_core::PrimitiveDescriptor] {
        &self.descriptors
    }

    /// Route one need: retrieve → assess → pick → write node + demand.
    /// `dry_run=true` returns the proposal without storing.
    pub fn compose_step(
        &self,
        store: &GraphStore,
        graph: &str,
        need: &str,
        top_m: usize,
        rationale: &str,
        dry_run: bool,
    ) -> Result<ComposeProposal, ComposeError> {
        let (snapshot, _) = store
            .get(graph)
            .ok_or_else(|| ComposeError::Unknown(graph.into()))?;
        // 200-node guard: refuse with an explanation, never silently grow.
        if snapshot.nodes.len() >= self.config.max_nodes {
            return Err(ComposeError::BudgetRefused(format!(
                "graph holds {} nodes (max {}): prune or abandon before routing `{need}`",
                snapshot.nodes.len(),
                self.config.max_nodes
            )));
        }
        let need_id = need_id_for(&snapshot, need);
        let routing_index = snapshot
            .nodes
            .values()
            .filter(|activation| activation.need_id == need_id)
            .count() as u32;
        if routing_index >= 3 {
            return Err(ComposeError::BudgetRefused(format!(
                "need `{need}` already routed {routing_index} times (ρ=3): reframe or escalate"
            )));
        }
        let (candidates, _) = self.discovery.discover(
            need,
            mm_primitive_discovery::DiscoveryMode::WholeLibrary,
            top_m,
        );
        let chosen = candidates.into_iter().next();
        let mut proposed = snapshot.clone();
        let mut routed = Vec::new();
        let mut uncovered = Vec::new();
        match chosen {
            Some(descriptor) => {
                let node = NodeId::new();
                let localized = format!("{} (via {})", need, descriptor.name);
                let rationale = rationale_text(rationale, &descriptor);
                proposed.nodes.insert(
                    node,
                    mm_primitive_core::Activation {
                        node,
                        primitive: descriptor.id,
                        request: localized.clone(),
                        state: mm_primitive_core::ActivationState::Proposed,
                        need_id: need_id.clone(),
                        routing_index,
                        rationale: rationale.clone(),
                        attempt: 0,
                        requested_timeout_ms: None,
                    },
                );
                routed.push(RoutedNeed {
                    need_id,
                    need: need.into(),
                    routing_index,
                    chosen: Some(descriptor.id),
                    localized_request: Some(localized),
                    rationale,
                });
            }
            None => {
                uncovered.push(need.into());
                routed.push(RoutedNeed {
                    need_id,
                    need: need.into(),
                    routing_index,
                    chosen: None,
                    localized_request: None,
                    rationale: "no covering primitive; left to the harness".into(),
                });
            }
        }
        let activations: Vec<_> = proposed.nodes.values().cloned().collect();
        let records = crate::demand::from_activations(&activations);
        let demand = crate::demand::audit(&records, 3);
        crate::demand::check_demand(&demand)?;
        let proposal = ComposeProposal {
            graph: proposed,
            demand,
            routed,
            uncovered,
        };
        if !dry_run {
            // Commit the routed node (the only mutation `compose step`
            // performs outside dry-run).
            if let Some(routed_need) = proposal.routed.iter().find(|need| need.chosen.is_some()) {
                let primitive = routed_need.chosen.expect("chosen");
                let request = routed_need.localized_request.clone().expect("request");
                store.add_node(
                    graph,
                    primitive,
                    request,
                    routed_need.need_id.clone(),
                    routed_need.routing_index,
                    routed_need.rationale.clone(),
                )?;
                store.record_demand(
                    graph,
                    proposal.demand.needs,
                    proposal.demand.routings,
                    proposal.demand.activations,
                );
            }
        }
        Ok(proposal)
    }

    /// Demand audit of a stored graph (Q10 reads this back).
    #[must_use]
    pub fn demand_of(&self, snapshot: &TaskGraph) -> DemandAudit {
        let activations: Vec<_> = snapshot.nodes.values().cloned().collect();
        crate::demand::audit(&crate::demand::from_activations(&activations), 3)
    }
}

/// Stable need id: first routing mints `need:<n>`, later routings of the
/// same text reuse it (localized requests keep the `need (via X)` shape).
fn need_id_for(snapshot: &TaskGraph, need: &str) -> String {
    for activation in snapshot.nodes.values() {
        if activation.request == *need || activation.request.starts_with(&format!("{need} (via ")) {
            return activation.need_id.clone();
        }
    }
    format!("need:{}", snapshot.nodes.len())
}

/// Rationale: caller text when present and within budget, else derived.
fn rationale_text(rationale: &str, descriptor: &mm_primitive_core::PrimitiveDescriptor) -> String {
    let trimmed = rationale.trim();
    if !trimmed.is_empty() {
        return trimmed.chars().take(280).collect();
    }
    let derived = format!(
        "{} covers the need: {}",
        descriptor.name, descriptor.interface.capability
    );
    derived.chars().take(280).collect()
}
