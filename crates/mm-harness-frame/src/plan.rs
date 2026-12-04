//! Harness graph + typed execution plan (§4 P11 design 4).

use serde::{Deserialize, Serialize};

/// Edge condition between harness nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeCondition {
    /// Always run the target.
    Always,
    /// Run on success of the source.
    OnSuccess,
    /// Run on failure of the source.
    OnFailure,
    /// Run when the named predicate holds.
    Predicate,
}

/// One node: wraps a control op, never an agent turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessNode {
    /// Op id.
    pub op: String,
    /// Node index in the graph.
    pub index: u32,
}

/// One directed edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessEdge {
    /// Source node index.
    pub from: u32,
    /// Target node index.
    pub to: u32,
    /// Condition.
    pub condition: EdgeCondition,
    /// Predicate name (only for `Predicate`).
    #[serde(default)]
    pub predicate: Option<String>,
}

/// The seed graph: entry → termination, always available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessGraph {
    /// Nodes in index order.
    pub nodes: Vec<HarnessNode>,
    /// Edges.
    pub edges: Vec<HarnessEdge>,
    /// Entry node index.
    pub entry: u32,
    /// Termination node index.
    pub termination: u32,
    /// Revision round (re-plans keep the index, bump the round).
    pub revision_round: u32,
}

impl HarnessGraph {
    /// The always-available baseline: a single seed node that terminates.
    #[must_use]
    pub fn seed() -> Self {
        Self {
            nodes: vec![HarnessNode {
                op: "seed".into(),
                index: 0,
            }],
            edges: vec![],
            entry: 0,
            termination: 0,
            revision_round: 0,
        }
    }
}

/// The compiled, structurally valid execution plan handed to the coordinator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledPlan {
    /// Ops in execution order.
    pub ops: Vec<String>,
    /// Graph wiring.
    pub graph: HarnessGraph,
    /// Guard precedence decisions (conflict merges).
    #[serde(default)]
    pub guard_precedence: Vec<String>,
    /// Kept seed (no composition applied).
    pub kept_seed: bool,
}
