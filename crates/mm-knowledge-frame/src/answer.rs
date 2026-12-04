//! Answering from activated structure plus direct evidence (P8 design 8).
//!
//! The solver composes claims only from material it can point at: a unit in
//! an activated fragment or a retrieved span. A claim with neither is
//! refused, not softened. Unresolved aspects of the query are surfaced as
//! questions instead of guesses.

use serde::{Deserialize, Serialize};

use crate::activation::{ActivatedKnowledge, SourceEvidence};
use crate::model::SourceModel;
use crate::unit::{content_set, overlap, SemanticUnit};

/// What supports a claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportKind {
    /// A model unit.
    Unit,
    /// A retrieved source span.
    Span,
}

/// One support reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimSupport {
    /// Unit or span.
    pub kind: SupportKind,
    /// Id of the unit or span.
    pub id: String,
}

/// One answer claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    /// Claim text (the source's statement, not a paraphrase).
    pub text: String,
    /// Supporting material (never empty for an emitted claim).
    pub support: Vec<ClaimSupport>,
}

/// A claim the solver refused to make.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedClaim {
    /// Proposed text.
    pub text: String,
    /// Why it was refused.
    pub reason: String,
}

/// A grounded answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeAnswer {
    /// Claims, in presentation order.
    pub claims: Vec<Claim>,
    /// Every span the answer cites.
    pub citations: Vec<String>,
    /// Query aspects with no activated support.
    pub unresolved: Vec<String>,
    /// Proposed claims that were refused.
    pub refused: Vec<RefusedClaim>,
    /// True when every emitted claim has support.
    pub grounded: bool,
}

impl KnowledgeAnswer {
    /// Answer text (claims joined by newlines).
    #[must_use]
    pub fn text(&self) -> String {
        self.claims
            .iter()
            .map(|claim| claim.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Deterministic solver.
#[derive(Debug, Clone, Copy, Default)]
pub struct Solver {
    /// Maximum claims emitted.
    pub max_claims: usize,
}

impl Solver {
    /// Default solver (12 claims).
    #[must_use]
    pub fn new() -> Self {
        Self { max_claims: 12 }
    }

    /// Build an answer for `query`.
    #[must_use]
    pub fn answer(
        &self,
        query: &str,
        activated: &ActivatedKnowledge,
        model: &SourceModel,
    ) -> KnowledgeAnswer {
        // Presentation follows the activated structure (source order), and
        // inside each region the most relevant statements come first, so one
        // verbose section cannot crowd out the rest of the answer.
        let mut units: Vec<&SemanticUnit> = Vec::new();
        for fragment in &activated.model_fragments {
            let mut matched: Vec<&SemanticUnit> = fragment
                .unit_ids
                .iter()
                .filter_map(|id| model.unit(id))
                .filter(|unit| overlap(&unit.statement, query) > 0)
                .collect();
            matched.sort_by(|left, right| {
                overlap(&right.statement, query)
                    .cmp(&overlap(&left.statement, query))
                    .then(
                        model
                            .policy
                            .rank(left.kind.as_str())
                            .cmp(&model.policy.rank(right.kind.as_str())),
                    )
                    .then(left.id.cmp(&right.id))
            });
            matched.truncate(2);
            units.extend(matched);
        }
        if units.is_empty() {
            // No unit matches: every activated unit is still groundable, but
            // presenting all of them would answer a different question.
            for fragment in &activated.model_fragments {
                for id in &fragment.unit_ids {
                    if let Some(unit) = model.unit(id) {
                        units.push(unit);
                    }
                }
            }
        }
        units.truncate(self.max_claims);

        let mut claims: Vec<Claim> = units
            .iter()
            .map(|unit| Claim {
                text: unit.statement.clone(),
                support: std::iter::once(ClaimSupport {
                    kind: SupportKind::Unit,
                    id: unit.id.clone(),
                })
                .chain(unit.citations.iter().map(|citation| ClaimSupport {
                    kind: SupportKind::Span,
                    id: citation.span_id.clone(),
                }))
                .collect(),
            })
            .collect();

        if claims.is_empty() {
            // Direct evidence is a legitimate answer source.
            for evidence in &activated.source_evidence {
                claims.push(Claim {
                    text: evidence.text.clone(),
                    support: vec![ClaimSupport {
                        kind: SupportKind::Span,
                        id: evidence.span_id.clone(),
                    }],
                });
            }
        }

        let mut citations = Vec::new();
        for claim in &claims {
            for support in &claim.support {
                if support.kind == SupportKind::Span && !citations.contains(&support.id) {
                    citations.push(support.id.clone());
                }
            }
        }
        let grounded = !claims.is_empty() && claims.iter().all(|claim| !claim.support.is_empty());
        KnowledgeAnswer {
            claims,
            citations,
            unresolved: activated.unresolved_questions.clone(),
            refused: Vec::new(),
            grounded,
        }
    }

    /// Check caller-proposed claims against the activated material.
    ///
    /// A proposed claim is supported when an activated unit or retrieved span
    /// contains all of its content words. Anything else is refused (O3/O4:
    /// no invented values).
    #[must_use]
    pub fn review(
        &self,
        proposed: &[String],
        activated: &ActivatedKnowledge,
        model: &SourceModel,
    ) -> Vec<RefusedClaim> {
        let mut supported_words: Vec<std::collections::BTreeSet<String>> = Vec::new();
        for fragment in &activated.model_fragments {
            for id in &fragment.unit_ids {
                if let Some(unit) = model.unit(id) {
                    supported_words.push(content_set(&unit.statement));
                }
            }
        }
        for evidence in &activated.source_evidence {
            supported_words.push(content_set(&evidence.text));
        }
        proposed
            .iter()
            .filter_map(|claim| {
                let words = content_set(claim);
                if words.is_empty() {
                    return Some(RefusedClaim {
                        text: claim.clone(),
                        reason: "claim has no content words".into(),
                    });
                }
                let supported = supported_words
                    .iter()
                    .any(|available| words.is_subset(available));
                (!supported).then(|| RefusedClaim {
                    text: claim.clone(),
                    reason: "no activated unit or retrieved span supports this claim".into(),
                })
            })
            .collect()
    }
}

/// Fraction of the expected answer's content words present in the answer.
#[must_use]
pub fn score_answer(expected: &str, answer: &KnowledgeAnswer) -> f64 {
    let expected_words = content_set(expected);
    if expected_words.is_empty() {
        return 0.0;
    }
    let answered = content_set(&answer.text());
    expected_words.intersection(&answered).count() as f64 / expected_words.len() as f64
}

/// Convenience: does an answer cover every content word of `expected`?
#[must_use]
pub fn covers(expected: &str, answer: &KnowledgeAnswer) -> bool {
    score_answer(expected, answer) >= 1.0
}

impl From<&SourceEvidence> for ClaimSupport {
    fn from(evidence: &SourceEvidence) -> Self {
        Self {
            kind: SupportKind::Span,
            id: evidence.span_id.clone(),
        }
    }
}
