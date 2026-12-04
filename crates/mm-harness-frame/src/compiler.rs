//! Deterministic compiler `K` (§4 P11 design 5): resolve → contracts →
//! wire → control-flow checks → typed plan. Invalid candidates return
//! structured diagnostics for bounded correction, else seed is kept.
//!
//! NC5: an intent referencing an unknown op never reaches the actor —
//! compilation fails with a diagnostic and the caller falls back to seed.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::config::HarnessConfig;
use crate::op::HarnessOp;
use crate::plan::{CompiledPlan, EdgeCondition, HarnessEdge, HarnessGraph, HarnessNode};

/// One structured compiler diagnostic (also the golden contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Machine-readable code, e.g. `unknown-op`.
    pub code: String,
    /// Human detail.
    pub message: String,
    /// Op implicated, if any.
    pub op: Option<String>,
}

/// Compiler failure: diagnostics + seed fallback marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileError {
    /// Why compilation failed.
    pub diagnostics: Vec<Diagnostic>,
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "harness compilation failed: {:?}", self.diagnostics)
    }
}

impl std::error::Error for CompileError {}

fn unknown_op(op: &str) -> Diagnostic {
    Diagnostic {
        code: "unknown-op".into(),
        message: format!("intent references unknown op `{op}`; falling back to seed"),
        op: Some(op.into()),
    }
}

/// Compile an intent into the seed graph with contract dependencies.
///
/// Passes (in order):
/// 1. resolve ops (unknown → NC5 diagnostic);
/// 2. contract checks (dependencies present + ordered, conflicts absent,
///    setup satisfiable against `available`);
/// 3. wire edges (dependency order, `Always` chain);
/// 4. control-flow checks (reachability, termination reachable, acyclic —
///    an unbounded loop is rejected with its cycle).
#[allow(clippy::too_many_lines)]
pub fn compile(
    config: &HarnessConfig,
    library: &[HarnessOp],
    seed: &HarnessGraph,
    ops: &[String],
    available: &AvailableContext,
) -> Result<CompiledPlan, CompileError> {
    let mut diagnostics = Vec::new();
    if ops.len() > config.max_ops {
        diagnostics.push(Diagnostic {
            code: "too-many-ops".into(),
            message: format!("{} ops exceed max {}", ops.len(), config.max_ops),
            op: None,
        });
    }
    let by_id: BTreeMap<&str, &HarnessOp> = library.iter().map(|op| (op.id.as_str(), op)).collect();
    let mut resolved = Vec::new();
    for op in ops {
        match by_id.get(op.as_str()) {
            Some(resolved_op) => resolved.push(*resolved_op),
            None => diagnostics.push(unknown_op(op)),
        }
    }
    if !diagnostics.is_empty() {
        return Err(CompileError { diagnostics });
    }
    // Contract checks.
    let present: BTreeSet<&str> = resolved.iter().map(|op| op.id.as_str()).collect();
    for op in &resolved {
        for dep in &op.contract.dependencies {
            if !present.contains(dep.as_str()) {
                diagnostics.push(Diagnostic {
                    code: "unsatisfied-dependency".into(),
                    message: format!("`{}` requires missing `{dep}`", op.id),
                    op: Some(op.id.clone()),
                });
            }
        }
        for conflict in &op.contract.conflicts {
            if present.contains(conflict.as_str()) {
                diagnostics.push(Diagnostic {
                    code: "guard-conflict".into(),
                    message: format!("`{}` conflicts with `{conflict}`", op.id),
                    op: Some(op.id.clone()),
                });
            }
        }
        for file in &op.contract.setup.files {
            if !available.files.contains(file) {
                diagnostics.push(Diagnostic {
                    code: "unsatisfiable-setup".into(),
                    message: format!("`{}` needs missing file `{file}`", op.id),
                    op: Some(op.id.clone()),
                });
            }
        }
        for var in &op.contract.setup.env_vars {
            if !available.env_vars.contains(var) {
                diagnostics.push(Diagnostic {
                    code: "unsatisfiable-setup".into(),
                    message: format!("`{}` needs missing env `{var}`", op.id),
                    op: Some(op.id.clone()),
                });
            }
        }
    }
    // Dependency order: every dep must appear before its dependent.
    let position: BTreeMap<&str, usize> = resolved
        .iter()
        .enumerate()
        .map(|(index, op)| (op.id.as_str(), index))
        .collect();
    for op in &resolved {
        for dep in &op.contract.dependencies {
            if let (Some(before), Some(after)) =
                (position.get(dep.as_str()), position.get(op.id.as_str()))
            {
                if before >= after {
                    diagnostics.push(Diagnostic {
                        code: "dependency-order".into(),
                        message: format!("`{dep}` must run before `{}`", op.id),
                        op: Some(op.id.clone()),
                    });
                }
            }
        }
    }
    if !diagnostics.is_empty() {
        return Err(CompileError { diagnostics });
    }
    // Wire edges: linear Always chain over the resolved order.
    let nodes: Vec<HarnessNode> = resolved
        .iter()
        .enumerate()
        .map(|(index, op)| HarnessNode {
            op: op.id.clone(),
            index: index as u32,
        })
        .collect();
    let mut edges = Vec::new();
    for window in 0..nodes.len().saturating_sub(1) {
        edges.push(HarnessEdge {
            from: window as u32,
            to: window as u32 + 1,
            condition: EdgeCondition::Always,
            predicate: None,
        });
    }
    let graph = HarnessGraph {
        nodes,
        edges,
        entry: 0,
        termination: resolved.len().saturating_sub(1) as u32,
        revision_round: seed.revision_round,
    };
    // Control-flow checks.
    let flow = check_flow(&graph);
    if !flow.is_empty() {
        return Err(CompileError { diagnostics: flow });
    }
    if config.strict {
        let structural = validate_structure(&graph, &resolved);
        if !structural.is_empty() {
            return Err(CompileError {
                diagnostics: structural,
            });
        }
    }
    Ok(CompiledPlan {
        ops: resolved.iter().map(|op| op.id.clone()).collect(),
        graph,
        guard_precedence: vec![],
        kept_seed: false,
    })
}

/// What the environment offers for setup satisfiability.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableContext {
    /// Files present.
    pub files: BTreeSet<String>,
    /// Env vars set.
    pub env_vars: BTreeSet<String>,
    /// Services available.
    pub services: BTreeSet<String>,
}

/// Control-flow checks: reachability from entry, termination reachable, no
/// cycle (an unbounded loop), every branch continues or terminates.
#[must_use]
pub fn check_flow(graph: &HarnessGraph) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    if graph.nodes.is_empty() {
        diagnostics.push(Diagnostic {
            code: "empty-graph".into(),
            message: "harness graph has no nodes".into(),
            op: None,
        });
        return diagnostics;
    }
    // Reachability from entry.
    let mut reachable = BTreeSet::new();
    let mut frontier = vec![graph.entry];
    while let Some(node) = frontier.pop() {
        if !reachable.insert(node) {
            continue;
        }
        for edge in &graph.edges {
            if edge.from == node {
                frontier.push(edge.to);
            }
        }
    }
    for node in &graph.nodes {
        if !reachable.contains(&node.index) {
            diagnostics.push(Diagnostic {
                code: "unreachable".into(),
                message: format!("node {} unreachable from entry", node.index),
                op: Some(node.op.clone()),
            });
        }
    }
    if !reachable.contains(&graph.termination) {
        diagnostics.push(Diagnostic {
            code: "termination-unreachable".into(),
            message: "termination not reachable".into(),
            op: None,
        });
    }
    // Cycle detection (iterative DFS).
    let mut color: BTreeMap<u32, u8> = BTreeMap::new();
    let adjacency: BTreeMap<u32, Vec<u32>> = {
        let mut map: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for edge in &graph.edges {
            map.entry(edge.from).or_default().push(edge.to);
        }
        map
    };
    for node in &graph.nodes {
        if color.get(&node.index).copied().unwrap_or(0) != 0 {
            continue;
        }
        let mut stack = vec![(node.index, false)];
        while let Some((current, processed)) = stack.pop() {
            if processed {
                color.insert(current, 2);
                continue;
            }
            if color.get(&current).copied().unwrap_or(0) == 1 {
                continue;
            }
            color.insert(current, 1);
            stack.push((current, true));
            if let Some(next) = adjacency.get(&current) {
                for target in next {
                    match color.get(target).copied().unwrap_or(0) {
                        0 => stack.push((*target, false)),
                        1 => diagnostics.push(Diagnostic {
                            code: "unbounded-loop".into(),
                            message: format!("cycle through node {target}"),
                            op: None,
                        }),
                        _ => {}
                    }
                }
            }
        }
    }
    diagnostics
}

/// Structural validation: endpoints exist, exactly one edge from/to per
/// edge record, termination terminates (no outgoing), entry/termination
/// indices valid.
#[must_use]
pub fn validate_structure(graph: &HarnessGraph, ops: &[&HarnessOp]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let known: BTreeSet<&str> = ops.iter().map(|op| op.id.as_str()).collect();
    for node in &graph.nodes {
        if node.op != "seed" && !known.contains(node.op.as_str()) {
            diagnostics.push(Diagnostic {
                code: "unsupported-op".into(),
                message: format!("node {} wraps unsupported op `{}`", node.index, node.op),
                op: Some(node.op.clone()),
            });
        }
    }
    let indices: BTreeSet<u32> = graph.nodes.iter().map(|node| node.index).collect();
    if !indices.contains(&graph.entry) || !indices.contains(&graph.termination) {
        diagnostics.push(Diagnostic {
            code: "bad-entry-termination".into(),
            message: "entry or termination index invalid".into(),
            op: None,
        });
    }
    for edge in &graph.edges {
        if !indices.contains(&edge.from) || !indices.contains(&edge.to) {
            diagnostics.push(Diagnostic {
                code: "dangling-edge".into(),
                message: format!("edge {}→{} dangles", edge.from, edge.to),
                op: None,
            });
        }
        if edge.condition == EdgeCondition::Predicate && edge.predicate.is_none() {
            diagnostics.push(Diagnostic {
                code: "predicate-without-name".into(),
                message: format!("edge {}→{} lacks a predicate name", edge.from, edge.to),
                op: None,
            });
        }
    }
    for edge in &graph.edges {
        if edge.from == graph.termination {
            diagnostics.push(Diagnostic {
                code: "termination-continues".into(),
                message: "termination node has an outgoing edge".into(),
                op: None,
            });
        }
    }
    diagnostics
}
