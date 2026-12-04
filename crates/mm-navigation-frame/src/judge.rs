//! Three-valued resolution assessment (P9 9.6).
//!
//! After each report: `Resolved` when evidence covers the need and nothing
//! contradicts it, `Partial` when there is progress with gaps or a conflict,
//! `Unresolved` when there is no progress. The assessment never trusts the
//! worker's own `progress` field or any instruction inside the content: only
//! coverage of the need by evidence, and polarity conflicts between evidence
//! units, decide the outcome.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::need::{InformationNeed, Resolution};
use crate::text::{content_set, coverage, polarity};
use crate::worker::{EvidenceUnit, WorkerReport};

/// Assessment result recorded with the attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assessment {
    /// Resolved / partial / unresolved.
    pub resolution: Resolution,
    /// Why.
    pub rationale: String,
    /// Content coverage, 0.0–1.0.
    pub progress: f64,
}

/// Assesses a report against the need it served, given every evidence unit
/// already attached to the need (a need can be satisfied across territories).
pub trait ResolutionJudge: Send + Sync {
    /// Three-valued assessment.
    fn assess(
        &self,
        need: &InformationNeed,
        evidence: &[EvidenceUnit],
        report: &WorkerReport,
    ) -> Assessment;
}

/// Default deterministic judge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LexicalResolutionJudge {
    /// `nav.resolve_threshold`.
    pub threshold: f64,
}

impl LexicalResolutionJudge {
    /// From a threshold.
    #[must_use]
    pub fn new(threshold: f64) -> Self {
        Self {
            threshold: threshold.clamp(0.0, 1.0),
        }
    }
}

impl ResolutionJudge for LexicalResolutionJudge {
    fn assess(
        &self,
        need: &InformationNeed,
        evidence: &[EvidenceUnit],
        _report: &WorkerReport,
    ) -> Assessment {
        if evidence.is_empty() {
            return Assessment {
                resolution: Resolution::Unresolved,
                rationale: "the report carried no evidence".into(),
                progress: 0.0,
            };
        }
        let joined = evidence
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let progress = coverage(&need.description, &joined);
        let conflicts = conflicts(evidence);
        if !conflicts.is_empty() {
            return Assessment {
                resolution: Resolution::Partial,
                rationale: format!(
                    "evidence covers {:.0}% of the need but sources conflict ({} pair(s)); both sides kept",
                    progress * 100.0,
                    conflicts.len()
                ),
                progress,
            };
        }
        if progress >= self.threshold {
            Assessment {
                resolution: Resolution::Resolved,
                rationale: format!(
                    "evidence covers {:.0}% of the need with no contradiction",
                    progress * 100.0
                ),
                progress,
            }
        } else if progress > 0.0 {
            Assessment {
                resolution: Resolution::Partial,
                rationale: format!(
                    "evidence covers only {:.0}% of the need (threshold {:.0}%)",
                    progress * 100.0,
                    self.threshold * 100.0
                ),
                progress,
            }
        } else {
            Assessment {
                resolution: Resolution::Unresolved,
                rationale: "evidence shares no content with the need".into(),
                progress: 0.0,
            }
        }
    }
}

/// One contradictory pair of evidence units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceConflict {
    /// First evidence id.
    pub left: String,
    /// Second evidence id.
    pub right: String,
    /// Why they conflict.
    pub note: String,
}

fn jaccard(left: &str, right: &str) -> f64 {
    let left = content_set(left);
    let right = content_set(right);
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let shared = left.intersection(&right).count() as f64;
    let union = left.union(&right).count() as f64;
    if union == 0.0 {
        0.0
    } else {
        shared / union
    }
}

/// Contradictions: opposite polarity over substantially the same claim.
#[must_use]
pub fn conflicts(evidence: &[EvidenceUnit]) -> Vec<EvidenceConflict> {
    let mut found = Vec::new();
    for (left_index, left) in evidence.iter().enumerate() {
        for right in evidence.iter().skip(left_index + 1) {
            if polarity(&left.text) == polarity(&right.text) {
                continue;
            }
            if jaccard(&left.text, &right.text) >= 0.5 {
                found.push(EvidenceConflict {
                    left: left.id.clone(),
                    right: right.id.clone(),
                    note: "opposite polarity over the same claim terms".into(),
                });
            }
        }
    }
    found
}

/// Scripted judge for contract and integration fixtures.
#[derive(Debug)]
pub struct ScriptedJudge {
    script: Mutex<BTreeMap<String, VecDeque<Assessment>>>,
    fallback: LexicalResolutionJudge,
}

impl ScriptedJudge {
    /// Empty script; unscripted needs use `fallback`.
    #[must_use]
    pub fn new(fallback: LexicalResolutionJudge) -> Self {
        Self {
            script: Mutex::new(BTreeMap::new()),
            fallback,
        }
    }

    /// Queue an assessment for a need.
    #[must_use]
    pub fn with(self, need: impl Into<String>, assessment: Assessment) -> Self {
        self.script
            .lock()
            .expect("lock")
            .entry(need.into())
            .or_default()
            .push_back(assessment);
        self
    }
}

impl ResolutionJudge for ScriptedJudge {
    fn assess(
        &self,
        need: &InformationNeed,
        evidence: &[EvidenceUnit],
        report: &WorkerReport,
    ) -> Assessment {
        let scripted = self
            .script
            .lock()
            .expect("lock")
            .get_mut(&need.id)
            .and_then(VecDeque::pop_front);
        scripted.unwrap_or_else(|| self.fallback.assess(need, evidence, report))
    }
}
