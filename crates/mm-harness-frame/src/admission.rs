//! Admission pipeline (§4 P11 design 9–9a, build 11.6).
//!
//! Offline mining is the only path that admits without review. The online
//! path (`library validate` → `library publish`) enters a review queue
//! requiring mechanism tests green, scope + contract declared, a matched
//! A/B run on ≥5 development tasks with non-negative delta, and a recorded
//! human approval. Versions are immutable once admitted.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::mining::{matched_delta, MatchedRun};

/// A candidate op awaiting admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Op id.
    pub id: String,
    /// Version proposed.
    pub version: String,
    /// Mechanism tests, all of which must be green.
    pub tests: Vec<String>,
    /// Tests actually passing.
    pub tests_passing: Vec<String>,
    /// Scope declared.
    pub scope_declared: bool,
    /// Contract declared.
    pub contract_declared: bool,
    /// Matched A/B runs.
    pub matched_runs: Vec<MatchedRun>,
    /// Human approver identity (`prov:Agent`), if any.
    pub approver: Option<String>,
}

/// Why admission was refused.
#[derive(Debug, Error, PartialEq)]
pub enum AdmissionError {
    /// Mechanism tests not all green.
    #[error("mechanism tests failing: {0:?}")]
    TestsFailing(Vec<String>),
    /// Scope or contract missing.
    #[error("scope and contract must both be declared")]
    ScopeOrContractMissing,
    /// Too few matched runs (< 5).
    #[error("need >= 5 matched runs, saw {0}")]
    TooFewRuns(usize),
    /// Matched delta below the bar.
    #[error("matched delta {0} below minimum {1}")]
    NegativeDelta(f64, f64),
    /// Online path without a recorded human approval.
    #[error("online admission requires a human approval")]
    ReviewRequired,
}

/// Admission record: what was checked, with which delta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdmissionRecord {
    /// Op id.
    pub op_id: String,
    /// Version admitted.
    pub version: String,
    /// Checks run.
    pub checks: Vec<String>,
    /// Matched delta.
    pub delta: f64,
    /// Offline (mined) or online (reviewed) path.
    pub online: bool,
    /// Approver identity (online) or `miner` (offline).
    pub approver: String,
    /// All passed.
    pub passed: bool,
}

/// Admit a candidate. `online=true` enforces the review queue.
pub fn admit(
    candidate: &Candidate,
    min_delta: f64,
    online: bool,
) -> Result<AdmissionRecord, AdmissionError> {
    let failing: Vec<String> = candidate
        .tests
        .iter()
        .filter(|test| !candidate.tests_passing.contains(test))
        .cloned()
        .collect();
    if !failing.is_empty() {
        return Err(AdmissionError::TestsFailing(failing));
    }
    if !(candidate.scope_declared && candidate.contract_declared) {
        return Err(AdmissionError::ScopeOrContractMissing);
    }
    if candidate.matched_runs.len() < 5 {
        return Err(AdmissionError::TooFewRuns(candidate.matched_runs.len()));
    }
    let delta = matched_delta(&candidate.matched_runs);
    if delta < min_delta {
        return Err(AdmissionError::NegativeDelta(delta, min_delta));
    }
    let approver = if online {
        match &candidate.approver {
            Some(approver) => approver.clone(),
            None => return Err(AdmissionError::ReviewRequired),
        }
    } else {
        "miner".into()
    };
    Ok(AdmissionRecord {
        op_id: candidate.id.clone(),
        version: candidate.version.clone(),
        checks: vec![
            "mechanism_tests".into(),
            "scope_contract".into(),
            "matched_delta".into(),
            if online {
                "human_review"
            } else {
                "offline_mining"
            }
            .into(),
        ],
        delta,
        online,
        approver,
        passed: true,
    })
}
