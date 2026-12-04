//! Grounding and preservation gates (P8 8.4) and the only revision commit
//! path (P8 exit gate: O4, O10).
//!
//! Grounding rejects a unit unless a cited span exists, the quote still
//! matches it, and the span entails the statement. Preservation rejects a
//! rewrite that drops a meaning the model already supported. Both are
//! deterministic over a pluggable entailment judge, so a scripted judge can
//! exercise the neutral/contradiction paths without a model.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::model::{CommitRecord, SourceModel, StageRecord};
use crate::source::{estimate_tokens, SourceIndex};
use crate::unit::{content_set, has_denial, normalize, SemanticUnit, UnitKind};

/// Three-valued entailment of a statement by a passage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Entailment {
    /// The passage supports the statement.
    Entails,
    /// The passage neither supports nor contradicts it (including the
    /// "absence of evidence" case: a negative claim needs a denial).
    Neutral,
    /// The passage asserts the opposite.
    Contradicts,
}

/// Span-level entailment judge.
pub trait EntailmentJudge: Send + Sync + std::fmt::Debug {
    /// Judge `statement` against one passage.
    fn judge(&self, statement: &str, excerpt: &str) -> Entailment;
}

/// Deterministic lexical judge: the statement's content words must appear in
/// the passage, and their polarity must agree.
#[derive(Debug, Clone, Copy, Default)]
pub struct LexicalJudge;

impl EntailmentJudge for LexicalJudge {
    fn judge(&self, statement: &str, excerpt: &str) -> Entailment {
        let statement_words = content_set(statement);
        if statement_words.is_empty() {
            return Entailment::Neutral;
        }
        let excerpt_words = content_set(excerpt);
        if !statement_words.is_subset(&excerpt_words) {
            return Entailment::Neutral;
        }
        match (has_denial(statement), has_denial(excerpt)) {
            (true, true) | (false, false) => Entailment::Entails,
            // A negative statement over a positive passage is exactly the
            // "absence of evidence" trap: not support.
            (true, false) => Entailment::Neutral,
            (false, true) => Entailment::Contradicts,
        }
    }
}

/// Test judge: scripted verdict per statement, defaulting to lexical.
#[derive(Debug, Default)]
pub struct ScriptedJudge {
    scripted: std::collections::BTreeMap<String, Entailment>,
    fallback: Option<Entailment>,
}

impl ScriptedJudge {
    /// Empty script.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Script one statement's verdict.
    #[must_use]
    pub fn with(mut self, statement: &str, verdict: Entailment) -> Self {
        self.scripted.insert(statement.into(), verdict);
        self
    }

    /// Verdict for unscripted statements (default: lexical).
    #[must_use]
    pub fn fallback(mut self, verdict: Entailment) -> Self {
        self.fallback = Some(verdict);
        self
    }
}

impl EntailmentJudge for ScriptedJudge {
    fn judge(&self, statement: &str, excerpt: &str) -> Entailment {
        if let Some(verdict) = self.scripted.get(statement) {
            return *verdict;
        }
        if let Some(verdict) = self.fallback {
            return verdict;
        }
        LexicalJudge.judge(statement, excerpt)
    }
}

/// Why a proposed unit was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum GroundingRejection {
    /// No citation at all.
    #[error("unit `{unit}` has no citation")]
    NoCitation {
        /// Unit id.
        unit: String,
    },
    /// Citation names a span the source does not have.
    #[error("unit `{unit}` cites unknown span `{span}`")]
    UnknownSpan {
        /// Unit id.
        unit: String,
        /// Span id.
        span: String,
    },
    /// Quote no longer matches the span (ingestion drift).
    #[error("unit `{unit}` quote drifted from span `{span}`")]
    QuoteDrift {
        /// Unit id.
        unit: String,
        /// Span id.
        span: String,
    },
    /// Citation, span, and unit disagree about the region.
    #[error("unit `{unit}` cites span `{span}` of another region")]
    RegionMismatch {
        /// Unit id.
        unit: String,
        /// Span id.
        span: String,
    },
    /// No cited span entails the statement.
    #[error("unit `{unit}` is not entailed by span `{span}`")]
    NotEntailed {
        /// Unit id.
        unit: String,
        /// Span id.
        span: String,
    },
    /// A cited span contradicts the statement.
    #[error("unit `{unit}` is contradicted by span `{span}`")]
    Contradicted {
        /// Unit id.
        unit: String,
        /// Span id.
        span: String,
    },
    /// A negative claim lacks a passage that states the denial.
    #[error("unit `{unit}` asserts a denial the span does not state")]
    NegationUnsupported {
        /// Unit id.
        unit: String,
        /// Span id.
        span: String,
    },
}

impl GroundingRejection {
    /// The unit the rejection applies to.
    #[must_use]
    pub fn unit(&self) -> &str {
        match self {
            Self::NoCitation { unit }
            | Self::UnknownSpan { unit, .. }
            | Self::QuoteDrift { unit, .. }
            | Self::RegionMismatch { unit, .. }
            | Self::NotEntailed { unit, .. }
            | Self::Contradicted { unit, .. }
            | Self::NegationUnsupported { unit, .. } => unit,
        }
    }
}

/// Grounding gate outcome for one unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedUnit {
    /// Unit id.
    pub unit_id: String,
    /// Why it was rejected.
    pub reason: GroundingRejection,
}

/// Result of grounding a batch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroundingReport {
    /// Units proposed.
    pub proposed: usize,
    /// Units accepted.
    pub accepted: usize,
    /// Rejections.
    pub rejected: Vec<RejectedUnit>,
}

impl GroundingReport {
    /// Share of proposed units that were fully supported.
    #[must_use]
    pub fn fully_supported_share(&self) -> f64 {
        if self.proposed == 0 {
            return 0.0;
        }
        self.accepted as f64 / self.proposed as f64
    }

    /// Share of proposed units that were rejected.
    #[must_use]
    pub fn unsupported_share(&self) -> f64 {
        if self.proposed == 0 {
            return 0.0;
        }
        self.rejected.len() as f64 / self.proposed as f64
    }
}

/// The grounding gate.
#[derive(Debug)]
pub struct GroundingGate {
    judge: Box<dyn EntailmentJudge>,
    require_span: bool,
}

impl GroundingGate {
    /// Gate with the default lexical judge.
    #[must_use]
    pub fn new(require_span: bool) -> Self {
        Self {
            judge: Box::new(LexicalJudge),
            require_span,
        }
    }

    /// Gate with a scripted judge (tests, recorded model doubles).
    #[must_use]
    pub fn with_judge(judge: Box<dyn EntailmentJudge>, require_span: bool) -> Self {
        Self {
            judge,
            require_span,
        }
    }

    /// Check one unit.
    pub fn check(
        &self,
        unit: &SemanticUnit,
        index: &SourceIndex,
    ) -> Result<(), GroundingRejection> {
        if unit.citations.is_empty() {
            if self.require_span {
                return Err(GroundingRejection::NoCitation {
                    unit: unit.id.clone(),
                });
            }
            // Without a span requirement the region text is the passage.
            let region_text: String = index
                .spans_of(&unit.region_id)
                .iter()
                .map(|span| span.text.clone())
                .collect::<Vec<_>>()
                .join(" ");
            return match self.judge.judge(&unit.statement, &region_text) {
                Entailment::Entails => Ok(()),
                Entailment::Contradicts => Err(GroundingRejection::Contradicted {
                    unit: unit.id.clone(),
                    span: unit.region_id.clone(),
                }),
                Entailment::Neutral => Err(GroundingRejection::NotEntailed {
                    unit: unit.id.clone(),
                    span: unit.region_id.clone(),
                }),
            };
        }
        let mut last_neutral: Option<String> = None;
        let mut contradicted: Option<String> = None;
        for citation in &unit.citations {
            let Some(span) = index.span(&citation.span_id) else {
                return Err(GroundingRejection::UnknownSpan {
                    unit: unit.id.clone(),
                    span: citation.span_id.clone(),
                });
            };
            if citation.region_id != span.region_id || span.region_id != unit.region_id {
                return Err(GroundingRejection::RegionMismatch {
                    unit: unit.id.clone(),
                    span: span.id.clone(),
                });
            }
            if !normalize(&span.text).contains(&normalize(&citation.quote)) {
                return Err(GroundingRejection::QuoteDrift {
                    unit: unit.id.clone(),
                    span: span.id.clone(),
                });
            }
            match self.judge.judge(&unit.statement, &span.text) {
                Entailment::Entails => {
                    if unit.is_negative() && !has_denial(&span.text) {
                        return Err(GroundingRejection::NegationUnsupported {
                            unit: unit.id.clone(),
                            span: span.id.clone(),
                        });
                    }
                    return Ok(());
                }
                Entailment::Contradicts => contradicted = Some(span.id.clone()),
                Entailment::Neutral => last_neutral = Some(span.id.clone()),
            }
        }
        if let Some(span) = contradicted {
            return Err(GroundingRejection::Contradicted {
                unit: unit.id.clone(),
                span,
            });
        }
        Err(GroundingRejection::NotEntailed {
            unit: unit.id.clone(),
            span: last_neutral.unwrap_or_default(),
        })
    }

    /// Ground a batch, keeping the accepted units.
    #[must_use]
    pub fn evaluate(
        &self,
        units: Vec<SemanticUnit>,
        index: &SourceIndex,
    ) -> (Vec<SemanticUnit>, GroundingReport) {
        let proposed = units.len();
        let mut accepted = Vec::new();
        let mut rejected = Vec::new();
        for unit in units {
            match self.check(&unit, index) {
                Ok(()) => accepted.push(unit),
                Err(reason) => rejected.push(RejectedUnit {
                    unit_id: reason.unit().to_string(),
                    reason,
                }),
            }
        }
        let accepted_count = accepted.len();
        (
            accepted,
            GroundingReport {
                proposed,
                accepted: accepted_count,
                rejected,
            },
        )
    }
}

/// A meaning the candidate no longer represents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostMeaning {
    /// Unit id in the parent model.
    pub unit_id: String,
    /// Meaning key.
    pub meaning_key: String,
    /// Statement that would be lost.
    pub statement: String,
}

/// Preservation gate outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreservationReport {
    /// Meanings in the parent.
    pub before: usize,
    /// Meanings retained by the candidate.
    pub retained: usize,
    /// Meanings that would be lost.
    pub lost: Vec<LostMeaning>,
    /// Whether the gate blocks this update.
    pub blocked: bool,
}

/// Preservation gate: a rewrite may not drop a supported meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreservationGate {
    /// Block on any loss (config `preservation.block_on_loss`).
    pub block_on_loss: bool,
}

impl PreservationGate {
    /// Gate with the plan default (block).
    #[must_use]
    pub fn new(block_on_loss: bool) -> Self {
        Self { block_on_loss }
    }

    /// Compare the parent's meanings with a candidate unit set.
    #[must_use]
    pub fn check(&self, parent: &[SemanticUnit], candidate: &[SemanticUnit]) -> PreservationReport {
        let candidate_keys: BTreeSet<String> =
            candidate.iter().map(SemanticUnit::meaning_key).collect();
        let candidate_words: Vec<(bool, BTreeSet<String>)> = candidate
            .iter()
            .map(|unit| (unit.is_negative(), content_set(&unit.statement)))
            .collect();
        let mut lost = Vec::new();
        for unit in parent {
            if candidate_keys.contains(&unit.meaning_key()) {
                continue;
            }
            let words = content_set(&unit.statement);
            let broader = candidate_words
                .iter()
                .any(|(negative, other)| *negative == unit.is_negative() && words.is_subset(other));
            if !broader {
                lost.push(LostMeaning {
                    unit_id: unit.id.clone(),
                    meaning_key: unit.meaning_key(),
                    statement: unit.statement.clone(),
                });
            }
        }
        PreservationReport {
            before: parent.len(),
            retained: parent.len() - lost.len(),
            blocked: self.block_on_loss && !lost.is_empty(),
            lost,
        }
    }

    /// Pick the candidate with the fewest lost meanings (deadlock escape).
    ///
    /// Two units that each block the other's rewrite are resolved by
    /// evaluating the batch and choosing the minimal-loss candidate; the
    /// caller is expected to flag the choice for human review when loss is
    /// unavoidable.
    #[must_use]
    pub fn choose_minimal_loss(
        &self,
        parent: &[SemanticUnit],
        candidates: &[Vec<SemanticUnit>],
    ) -> Option<(usize, PreservationReport)> {
        candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| (index, self.check(parent, candidate)))
            .min_by_key(|(index, report)| (report.lost.len(), *index))
    }
}

/// Revision-path failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommitError {
    /// The source moved; re-run learning before committing.
    #[error("source advanced since the model was built; revalidation required")]
    StaleSource,
    /// The rewrite would lose supported meanings.
    #[error("preservation gate blocked the update: {} meaning(s) would be lost", .0.lost.len())]
    MeaningLoss(PreservationReport),
    /// Every proposed unit was rejected.
    #[error("no proposed unit survived grounding ({} rejected)", .0.len())]
    NothingGrounded(Vec<RejectedUnit>),
}

/// One committed revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitReport {
    /// Grounding outcome.
    pub grounding: GroundingReport,
    /// Preservation outcome.
    pub preservation: PreservationReport,
    /// Units in the committed model.
    pub units: usize,
}

/// Commit a revision: ground the proposals, preserve prior meanings, then
/// publish. This is the only function that changes a model's units.
pub fn commit_revision(
    parent: &SourceModel,
    index: &SourceIndex,
    proposed: Vec<SemanticUnit>,
    grounding: &GroundingGate,
    preservation: &PreservationGate,
    now_epoch_s: u64,
) -> Result<(SourceModel, CommitReport), CommitError> {
    if parent.is_stale(index) {
        return Err(CommitError::StaleSource);
    }
    let (accepted, grounding_report) = grounding.evaluate(proposed.clone(), index);
    if !proposed.is_empty() && accepted.is_empty() {
        return Err(CommitError::NothingGrounded(grounding_report.rejected));
    }
    let mut units = parent.units.clone();
    for unit in &accepted {
        match units.iter_mut().find(|existing| existing.id == unit.id) {
            Some(existing) => *existing = unit.clone(),
            None => units.push(unit.clone()),
        }
    }
    let preservation_report = preservation.check(&parent.units, &units);
    if preservation_report.blocked {
        return Err(CommitError::MeaningLoss(preservation_report));
    }
    let mut child = parent.clone();
    child.model_version = parent.next_version();
    child.units = units.clone();
    let mut relations = parent.relations.clone();
    for unit in &accepted {
        for relation in &unit.relations {
            if relations.iter().any(|existing| {
                existing.from == relation.from
                    && existing.to == relation.to
                    && existing.label == relation.label
                    && existing.region_id == unit.region_id
            }) {
                continue;
            }
            relations.push(crate::model::ModelRelation {
                id: format!(
                    "relation:{}:{}:{}",
                    relation.from, relation.to, relation.label
                ),
                from: relation.from.clone(),
                to: relation.to.clone(),
                label: relation.label.clone(),
                region_id: unit.region_id.clone(),
                unit_id: Some(unit.id.clone()),
            });
        }
    }
    child.relations = relations;
    child.stages.push(StageRecord {
        stage: "commit".into(),
        source_version: index.version.clone(),
        source_hash: index.content_hash.clone(),
        model_version: child.model_version.clone(),
        units_before: parent.units.len(),
        units_after: child.units.len(),
        input_hash: crate::source::hex(&Sha256::digest(
            proposed
                .iter()
                .map(|unit| unit.id.as_str())
                .collect::<Vec<_>>()
                .join(",")
                .as_bytes(),
        )),
        output_hash: crate::source::hex(&Sha256::digest(
            accepted
                .iter()
                .map(|unit| unit.id.as_str())
                .collect::<Vec<_>>()
                .join(",")
                .as_bytes(),
        )),
        note: format!(
            "committed {} unit(s); {} rejected",
            accepted.len(),
            grounding_report.rejected.len()
        ),
    });
    let sequence = parent
        .commit
        .as_ref()
        .map_or(1, |commit| commit.sequence + 1);
    child.commit = Some(CommitRecord {
        sequence,
        parent: parent.commit.as_ref().map(|_| parent.model_version.clone()),
        grounding_accepted: grounding_report.accepted,
        grounding_rejected: grounding_report.rejected.len(),
        meanings_lost: preservation_report.lost.len(),
        policy_version: child.policy.version,
        committed_at_epoch_s: now_epoch_s,
    });
    Ok((
        child,
        CommitReport {
            grounding: grounding_report,
            preservation: preservation_report,
            units: units.len(),
        },
    ))
}

/// Approximate token cost of a unit (statement plus quote).
#[must_use]
pub fn unit_tokens(unit: &SemanticUnit) -> usize {
    let quote_chars: usize = unit
        .citations
        .iter()
        .map(|citation| citation.quote.chars().count())
        .sum();
    estimate_tokens(&unit.statement) + quote_chars.div_ceil(4)
}

/// Kinds present in a unit set (used by self-learning gap detection).
#[must_use]
pub fn kinds_present(units: &[SemanticUnit]) -> BTreeSet<UnitKind> {
    units.iter().map(|unit| unit.kind).collect()
}
