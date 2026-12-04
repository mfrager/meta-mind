//! Composer: model reads scopes, returns keep-seed or an intent (§4 P11 design 6).
//!
//! Bounded correction (default 2 rounds), then seed. The composer never sees
//! op implementations — scopes only.

use serde::{Deserialize, Serialize};

/// What the composer wants: op ids in execution order + rationale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompositionIntent {
    /// Op ids, execution order.
    pub ops: Vec<String>,
    /// Why these ops (≤280 chars at checkpoint, like P5 activations).
    pub rationale: String,
}

/// Composer output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComposerOutput {
    /// Keep the seed graph.
    KeepSeed {
        /// Why nothing applies.
        rationale: String,
    },
    /// Compose these ops.
    Compose(CompositionIntent),
}

/// A scope-only view for the composer (no implementation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeView {
    /// Op id.
    pub id: String,
    /// Positive conditions.
    pub positive: Vec<String>,
    /// Exclusions.
    pub exclusions: Vec<String>,
    /// Expected effects.
    pub expected_effects: Vec<String>,
}

impl From<&crate::op::HarnessOp> for ScopeView {
    fn from(op: &crate::op::HarnessOp) -> Self {
        Self {
            id: op.id.clone(),
            positive: op.scope.positive.clone(),
            exclusions: op.scope.exclusions.clone(),
            expected_effects: op.scope.expected_effects.clone(),
        }
    }
}

/// Deterministic scope-matching composer (the model seam's recorded double):
/// propose every op whose scope matches the task text, plus the transitive
/// closure of their declared contract dependencies (dependencies first),
/// in library order.
#[must_use]
pub fn compose_scopes(task_text: &str, library: &[crate::op::HarnessOp]) -> ComposerOutput {
    let by_id: std::collections::BTreeMap<&str, &crate::op::HarnessOp> =
        library.iter().map(|op| (op.id.as_str(), op)).collect();
    let mut matched: Vec<String> = library
        .iter()
        .filter(|op| op.scope_matches(task_text))
        .map(|op| op.id.clone())
        .collect();
    // Close over contract dependencies (recursively), then order deps-first.
    let mut closure: Vec<String> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = Default::default();
    fn visit(
        id: &str,
        by_id: &std::collections::BTreeMap<&str, &crate::op::HarnessOp>,
        seen: &mut std::collections::BTreeSet<String>,
        closure: &mut Vec<String>,
    ) {
        if !seen.insert(id.to_string()) {
            return;
        }
        if let Some(op) = by_id.get(id) {
            for dep in &op.contract.dependencies {
                visit(dep, by_id, seen, closure);
            }
        }
        closure.push(id.to_string());
    }
    // Unknown matched ids cannot happen here (matched from the library),
    // but guard anyway: keep only known ops.
    matched.retain(|id| by_id.contains_key(id.as_str()));
    for id in matched {
        visit(&id, &by_id, &mut seen, &mut closure);
    }
    let ops = closure;
    if ops.is_empty() {
        ComposerOutput::KeepSeed {
            rationale: "no scope matched the task".into(),
        }
    } else {
        ComposerOutput::Compose(CompositionIntent {
            ops,
            rationale: format!("scopes matched for task: {}", truncate(task_text, 200)),
        })
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        text.to_string()
    } else {
        format!("{}…", &text[..max])
    }
}

/// Bounded correction loop: validate with `check`, and on diagnostics allow
/// one correction attempt per round (drop the offending op), then seed.
/// Returns the accepted intent or `None` (keep seed).
pub fn correct_bounded(
    mut intent: CompositionIntent,
    rounds: u32,
    mut check: impl FnMut(&CompositionIntent) -> Vec<String>,
) -> Option<CompositionIntent> {
    for _ in 0..rounds.max(1) {
        let diagnostics = check(&intent);
        if diagnostics.is_empty() {
            return Some(intent);
        }
        // Correction: drop the first op named by a diagnostic, if any.
        let mut dropped = false;
        for diagnostic in &diagnostics {
            if let Some(op) = intent
                .ops
                .iter()
                .find(|op| diagnostic.contains(op.as_str()))
            {
                let op = op.clone();
                intent.ops.retain(|item| item != &op);
                intent.rationale = format!("dropped {op}: {diagnostic}");
                dropped = true;
                break;
            }
        }
        if !dropped || intent.ops.is_empty() {
            return None;
        }
    }
    if check(&intent).is_empty() {
        Some(intent)
    } else {
        None
    }
}
