//! Synthesis with a support matrix and a refusal path (P9 9.8).
//!
//! When the required needs are resolved, the synthesizer emits an answer made
//! only of claims that cite evidence; each row names the claim, the evidence,
//! and the need that asked for it. Conflicts are reported with both sides
//! kept, unsatisfied dependencies and residual open needs are listed, and a
//! required need without evidence becomes a refusal — never an unsupported
//! sentence.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::judge::{conflicts, EvidenceConflict};
use crate::need::{NeedGraph, Resolution};
use crate::worker::EvidenceUnit;

/// One row of the support matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportRow {
    /// Claim text, quoted from evidence.
    pub claim: String,
    /// Need that asked for it.
    pub need: String,
    /// Supporting evidence ids.
    pub evidence: Vec<String>,
    /// A conflicting pair touches this claim.
    pub conflict: bool,
}

/// A need still open at synthesis time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenNeed {
    /// Need id.
    pub id: String,
    /// Description.
    pub description: String,
    /// Status.
    pub resolution: Resolution,
}

/// A required claim withheld for lack of evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedClaim {
    /// What was asked for.
    pub text: String,
    /// Why it was withheld.
    pub reason: String,
}

/// The synthesis report (P9 exit artifact).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SynthesisReport {
    /// Answer text, or `None` when nothing is supported.
    pub answer: Option<String>,
    /// Claim → evidence → need rows.
    pub rows: Vec<SupportRow>,
    /// Contradictions across evidence.
    pub conflicts: Vec<EvidenceConflict>,
    /// Needs not resolved.
    pub open_needs: Vec<OpenNeed>,
    /// `(need, dependency)` pairs whose dependency did not resolve.
    pub unsatisfied_dependencies: Vec<(String, String)>,
    /// Required claims withheld.
    pub refused: Vec<RefusedClaim>,
    /// Every required need resolved, no unsatisfied dependency, no conflict.
    pub complete: bool,
    /// Share of required needs that resolved.
    pub confidence: f64,
    /// Operator-facing explanation.
    pub note: String,
}

/// The synthesizer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Synthesizer {
    /// `nav.synthesis.require_support`.
    pub require_support: bool,
    /// Claims one need may contribute.
    pub max_claims_per_need: usize,
}

impl Default for Synthesizer {
    fn default() -> Self {
        Self {
            require_support: true,
            max_claims_per_need: 2,
        }
    }
}

impl Synthesizer {
    /// Build the answer, matrix, refusal list, and open-need list.
    #[must_use]
    pub fn synthesize(&self, graph: &NeedGraph, evidence: &[EvidenceUnit]) -> SynthesisReport {
        let by_id: std::collections::BTreeMap<&str, &EvidenceUnit> = evidence
            .iter()
            .map(|unit| (unit.id.as_str(), unit))
            .collect();
        let mut rows = Vec::new();
        let mut refused = Vec::new();
        let mut seen_claims = BTreeSet::new();
        let mut used_evidence: Vec<EvidenceUnit> = Vec::new();

        for need in &graph.needs {
            let mut attached: Vec<&EvidenceUnit> = need
                .evidence
                .iter()
                .filter_map(|id| by_id.get(id.as_str()).copied())
                .collect();
            attached
                .sort_by(|left, right| right.score.cmp(&left.score).then(left.id.cmp(&right.id)));
            if attached.is_empty() {
                if need.required && need.resolution != Resolution::Resolved {
                    refused.push(RefusedClaim {
                        text: need.description.clone(),
                        reason: "required need has no supporting evidence".into(),
                    });
                }
                continue;
            }
            for unit in attached.iter().take(self.max_claims_per_need.max(1)) {
                let claim = unit.text.trim().to_string();
                if claim.is_empty() || !seen_claims.insert(claim.clone()) {
                    continue;
                }
                used_evidence.push((*unit).clone());
                rows.push(SupportRow {
                    claim,
                    need: need.id.clone(),
                    evidence: vec![unit.id.clone()],
                    conflict: false,
                });
            }
        }

        let conflict_pairs = conflicts(&used_evidence);
        let conflicted: BTreeSet<String> = conflict_pairs
            .iter()
            .flat_map(|pair| [pair.left.clone(), pair.right.clone()])
            .collect();
        for row in &mut rows {
            row.conflict = row
                .evidence
                .iter()
                .any(|id| conflicted.contains(id.as_str()));
        }

        let mut unsatisfied_dependencies = Vec::new();
        for need in &graph.needs {
            for dependency in &need.dependencies {
                let resolved = graph
                    .need(dependency)
                    .is_some_and(|entry| entry.resolution == Resolution::Resolved);
                if !resolved {
                    unsatisfied_dependencies.push((need.id.clone(), dependency.clone()));
                }
            }
        }

        let open_needs: Vec<OpenNeed> = graph
            .open_needs()
            .into_iter()
            .map(|need| OpenNeed {
                id: need.id.clone(),
                description: need.description.clone(),
                resolution: need.resolution,
            })
            .collect();

        let required: Vec<&crate::need::InformationNeed> =
            graph.needs.iter().filter(|need| need.required).collect();
        let required_resolved = required
            .iter()
            .filter(|need| need.resolution == Resolution::Resolved)
            .count();
        let confidence = if required.is_empty() {
            if rows.is_empty() || !conflict_pairs.is_empty() {
                0.0
            } else {
                1.0
            }
        } else {
            required_resolved as f64 / required.len() as f64
        };

        let blocked = required_resolved < required.len()
            || !unsatisfied_dependencies.is_empty()
            || !conflict_pairs.is_empty();
        let complete = !blocked;

        // Every row carries evidence, so an emitted claim is supported by
        // construction; `require_support` decides whether an unresolved
        // required need blocks completeness (and therefore the answer).
        let answer =
            if rows.is_empty() || (self.require_support && required_resolved < required.len()) {
                None
            } else {
                Some(
                    rows.iter()
                        .map(|row| row.claim.clone())
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            };

        let note = if answer.is_none() {
            if refused.is_empty() {
                "no evidence was found for any need".to_string()
            } else {
                format!(
                    "unable to answer: {} required need(s) have no supporting evidence",
                    refused.len()
                )
            }
        } else if blocked {
            format!(
                "partial answer: {} need(s) open, {} unsatisfied dependency(ies), {} conflict(s)",
                open_needs.len(),
                unsatisfied_dependencies.len(),
                conflict_pairs.len()
            )
        } else {
            "all required needs resolved with supporting evidence".to_string()
        };

        SynthesisReport {
            answer,
            rows,
            conflicts: conflict_pairs,
            open_needs,
            unsatisfied_dependencies,
            refused,
            complete,
            confidence,
            note,
        }
    }
}
