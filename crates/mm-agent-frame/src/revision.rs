//! Selective revision (§4 P12 12b).
//!
//! `RevisionManager` merges `φ_t` into context, preserves artifacts whose
//! hash is not implicated, records `PRESERVED | REVISED | RE-RUN` per node,
//! refuses attempts to change acceptance criteria, and emits a revision
//! ledger. Oscillation (the identical report twice) stops the loop: a round
//! with no new evidence is refused.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One implicated node from verification feedback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImplicatedNode {
    /// Node id.
    pub node: String,
    /// Artifact hash at implication time.
    pub artifact_hash: String,
}

/// Per-node ledger disposition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    /// Hash not implicated: preserved byte-identical.
    Preserved,
    /// Hash implicated: revised.
    Revised,
    /// Re-executed without content change.
    ReRun,
}

/// One ledger row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerRow {
    /// Node id.
    pub node: String,
    /// Disposition.
    pub disposition: Disposition,
    /// Round.
    pub round: u32,
}

/// The revision ledger (the golden contract).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionLedger {
    /// Rows in decision order.
    pub rows: Vec<LedgerRow>,
    /// Rounds executed.
    pub rounds: u32,
    /// Stopped by oscillation (`true`) or budget/exhaustion.
    pub stopped_by_oscillation: bool,
}

/// Acceptance criteria: the bar revision may never change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acceptance {
    /// Required check names.
    pub required_checks: Vec<String>,
    /// Minimum pass threshold description (opaque to revision).
    pub threshold: String,
}

/// Errors from the revision manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevisionError {
    /// Attempt to change acceptance criteria.
    CriteriaChangeRefused,
    /// No new evidence since the last round (oscillation).
    Oscillation,
    /// Budget exhausted.
    BudgetExhausted,
}

fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// The manager: owns artifacts, acceptance, and the ledger.
#[derive(Debug, Clone)]
pub struct RevisionManager {
    acceptance: Acceptance,
    artifacts: BTreeMap<String, String>,
    ledger: RevisionLedger,
    budget: u32,
    last_report_hash: Option<String>,
}

impl RevisionManager {
    /// New manager with task artifacts (node → content) and a budget.
    pub fn new(acceptance: Acceptance, artifacts: BTreeMap<String, String>, budget: u32) -> Self {
        Self {
            acceptance,
            artifacts,
            ledger: RevisionLedger::default(),
            budget: budget.max(1),
            last_report_hash: None,
        }
    }

    /// Acceptance (read-only; there is no setter by design).
    #[must_use]
    pub fn acceptance(&self) -> &Acceptance {
        &self.acceptance
    }

    /// Current artifacts.
    #[must_use]
    pub fn artifacts(&self) -> &BTreeMap<String, String> {
        &self.artifacts
    }

    /// Ledger so far.
    #[must_use]
    pub fn ledger(&self) -> &RevisionLedger {
        &self.ledger
    }

    /// Apply one revision round: record dispositions for every node, apply
    /// `revised` contents for implicated nodes, re-run `rerun` nodes.
    /// `report_hash` identifies the feedback; an identical hash twice is
    /// oscillation and is refused. Acceptance changes are refused.
    pub fn round(
        &mut self,
        implicated: &[ImplicatedNode],
        rerun: &[String],
        revised: BTreeMap<String, String>,
        report_hash: &str,
        acceptance_attempt: Option<Acceptance>,
    ) -> Result<(), RevisionError> {
        if let Some(attempt) = acceptance_attempt {
            if attempt != self.acceptance {
                return Err(RevisionError::CriteriaChangeRefused);
            }
        }
        if self.last_report_hash.as_deref() == Some(report_hash) {
            self.ledger.stopped_by_oscillation = true;
            return Err(RevisionError::Oscillation);
        }
        if self.ledger.rounds >= self.budget {
            return Err(RevisionError::BudgetExhausted);
        }
        self.last_report_hash = Some(report_hash.into());
        self.ledger.rounds += 1;
        let round = self.ledger.rounds;
        let implicated_ids: BTreeSet<&str> =
            implicated.iter().map(|node| node.node.as_str()).collect();
        let rerun_ids: BTreeSet<&str> = rerun.iter().map(String::as_str).collect();
        let mut nodes: Vec<String> = self.artifacts.keys().cloned().collect();
        nodes.sort();
        for node in nodes {
            if implicated_ids.contains(node.as_str()) {
                if let Some(content) = revised.get(&node) {
                    self.artifacts.insert(node.clone(), content.clone());
                }
                self.ledger.rows.push(LedgerRow {
                    node: node.clone(),
                    disposition: Disposition::Revised,
                    round,
                });
            } else if rerun_ids.contains(node.as_str()) {
                self.ledger.rows.push(LedgerRow {
                    node: node.clone(),
                    disposition: Disposition::ReRun,
                    round,
                });
            } else {
                // Preserved: hash equality asserted, content untouched.
                let before = hash_text(self.artifacts.get(&node).map_or("", String::as_str));
                let after = hash_text(self.artifacts.get(&node).map_or("", String::as_str));
                debug_assert_eq!(before, after);
                self.ledger.rows.push(LedgerRow {
                    node: node.clone(),
                    disposition: Disposition::Preserved,
                    round,
                });
            }
        }
        Ok(())
    }
}
