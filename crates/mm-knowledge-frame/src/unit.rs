//! `SemanticUnit` and citations (P8 design 1).
//!
//! A unit is the model's representation of one thing the source says:
//! a property, a mechanism, a condition, an exception, a negative claim, or
//! a relation between entities. Every unit carries at least one citation to
//! a source span; a unit without one is not a model record, it is a guess.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::source::SourceIndex;

/// What kind of statement a unit represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    /// Plain property ("the log is append-only").
    Property,
    /// Mechanism ("rotation happens by renaming").
    Mechanism,
    /// Condition ("eviction requires an approved ticket").
    Condition,
    /// Exception ("retention is 90 days except for audits").
    Exception,
    /// Negative claim ("anonymous reads are not permitted").
    Negative,
    /// Relation between two entities.
    Relation,
}

impl UnitKind {
    /// Stable wire name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Property => "property",
            Self::Mechanism => "mechanism",
            Self::Condition => "condition",
            Self::Exception => "exception",
            Self::Negative => "negative",
            Self::Relation => "relation",
        }
    }

    /// Parse a wire name; unknown kinds are errors (never silently mapped).
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "property" => Some(Self::Property),
            "mechanism" => Some(Self::Mechanism),
            "condition" => Some(Self::Condition),
            "exception" => Some(Self::Exception),
            "negative" => Some(Self::Negative),
            "relation" => Some(Self::Relation),
            _ => None,
        }
    }
}

/// Which learning stage produced a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitOrigin {
    /// Stage 1 extraction.
    Constructed,
    /// Stage 2 self-directed learning.
    SelfLearn,
    /// Stage 3 task-guided learning.
    TaskLearn,
}

impl UnitOrigin {
    /// Stable wire name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Constructed => "constructed",
            Self::SelfLearn => "self_learn",
            Self::TaskLearn => "task_learn",
        }
    }
}

/// One citation: which passage supports the statement, and the exact quote
/// that was read (so ingestion drift is detectable).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    /// Span id.
    pub span_id: String,
    /// Region of the span (denormalized for graph queries).
    pub region_id: String,
    /// Quote read from the span.
    pub quote: String,
}

/// A relation between two entities asserted by a sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitRelation {
    /// Source entity id.
    pub from: String,
    /// Target entity id.
    pub to: String,
    /// Relation label (`depends-on`, `mentions`, ...).
    pub label: String,
}

/// One grounded statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticUnit {
    /// Stable unit id (`unit:span:...#0`).
    pub id: String,
    /// Owning region.
    pub region_id: String,
    /// The statement, in the source's terms.
    pub statement: String,
    /// Properties the statement attributes.
    pub properties: Vec<String>,
    /// Mechanisms it names.
    pub mechanisms: Vec<String>,
    /// Conditions it imposes.
    pub conditions: Vec<String>,
    /// Exceptions it carves out.
    pub exceptions: Vec<String>,
    /// Relations it asserts.
    pub relations: Vec<UnitRelation>,
    /// Source support (at least one).
    pub citations: Vec<Citation>,
    /// Unit kind.
    pub kind: UnitKind,
    /// Producing stage.
    pub origin: UnitOrigin,
}

impl SemanticUnit {
    /// True when the statement is a denial.
    #[must_use]
    pub fn is_negative(&self) -> bool {
        self.kind == UnitKind::Negative
    }

    /// True when `term` appears (case-insensitively) in the statement.
    #[must_use]
    pub fn mentions(&self, term: &str) -> bool {
        self.statement.to_lowercase().contains(&term.to_lowercase())
    }

    /// Meaning key used by the preservation gate: polarity plus the sorted
    /// set of content words. Presentation changes keep the key; a dropped
    /// condition, exception, or qualifier does not.
    #[must_use]
    pub fn meaning_key(&self) -> String {
        let polarity = if self.is_negative() { "not" } else { "is" };
        format!(
            "{polarity}|{}",
            content_words(&self.statement)
                .into_iter()
                .collect::<Vec<_>>()
                .join(" ")
        )
    }

    /// Content words of the statement, in order.
    #[must_use]
    pub fn content_words(&self) -> Vec<String> {
        content_words(&self.statement)
    }
}

/// Unit validation failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnitError {
    /// Empty statement.
    #[error("unit `{0}` has an empty statement")]
    EmptyStatement(String),
    /// No citation.
    #[error("unit `{0}` has no citation")]
    NoCitation(String),
    /// Citation names a span that is not in the index.
    #[error("unit `{0}` cites unknown span `{1}`")]
    UnknownSpan(String, String),
    /// Citation and span disagree about the region.
    #[error("unit `{0}` cites span `{1}` of another region")]
    RegionMismatch(String, String),
    /// The quote is not present in the span (ingestion drift).
    #[error("unit `{0}` quote drifted from span `{1}`")]
    QuoteDrift(String, String),
}

/// Validate one unit against the index it was built from.
pub fn validate_unit(unit: &SemanticUnit, index: &SourceIndex) -> Result<(), Vec<UnitError>> {
    let mut errors = Vec::new();
    if unit.statement.trim().is_empty() {
        errors.push(UnitError::EmptyStatement(unit.id.clone()));
    }
    if unit.citations.is_empty() {
        errors.push(UnitError::NoCitation(unit.id.clone()));
    }
    for citation in &unit.citations {
        match index.span(&citation.span_id) {
            None => errors.push(UnitError::UnknownSpan(
                unit.id.clone(),
                citation.span_id.clone(),
            )),
            Some(span) => {
                if span.region_id != citation.region_id || span.region_id != unit.region_id {
                    errors.push(UnitError::RegionMismatch(
                        unit.id.clone(),
                        citation.span_id.clone(),
                    ));
                }
                if !normalize(&span.text).contains(&normalize(&citation.quote)) {
                    errors.push(UnitError::QuoteDrift(
                        unit.id.clone(),
                        citation.span_id.clone(),
                    ));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Validate a set of units; returns the first failure per unit.
pub fn validate_units(units: &[SemanticUnit], index: &SourceIndex) -> Vec<Vec<UnitError>> {
    units
        .iter()
        .filter_map(|unit| validate_unit(unit, index).err())
        .collect()
}

/// Words that carry no meaning for entailment, preservation, or retrieval.
const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "being", "by", "can", "could", "do", "does",
    "for", "from", "had", "has", "have", "how", "if", "in", "into", "is", "it", "its", "may",
    "must", "no", "not", "of", "on", "only", "or", "that", "the", "their", "them", "then", "there",
    "these", "they", "this", "those", "to", "under", "was", "were", "what", "when", "where",
    "which", "who", "whom", "whose", "why", "will", "with", "without", "would",
];

/// Lowercase alphanumeric tokens with a light suffix strip, minus stopwords.
#[must_use]
pub fn content_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    for char in text.chars() {
        if char.is_alphanumeric() {
            current.extend(char.to_lowercase());
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    let mut out: Vec<String> = words
        .into_iter()
        .filter(|word| !STOPWORDS.contains(&word.as_str()))
        .map(|word| stem(&word))
        .collect();
    out.dedup();
    out
}

/// Content-word set (deduplicated).
#[must_use]
pub fn content_set(text: &str) -> BTreeSet<String> {
    content_words(text).into_iter().collect()
}

/// Shared-content-word overlap of two texts.
#[must_use]
pub fn overlap(left: &str, right: &str) -> usize {
    let left = content_set(left);
    let right = content_set(right);
    left.intersection(&right).count()
}

fn stem(word: &str) -> String {
    for suffix in ["ing", "ed", "es", "s"] {
        if word.len() > suffix.len() + 3 {
            if let Some(stripped) = word.strip_suffix(suffix) {
                return stripped.to_string();
            }
        }
    }
    word.to_string()
}

/// Collapse whitespace and lowercase, for quote containment checks.
#[must_use]
pub fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Does `text` contain a denial cue?
#[must_use]
pub fn has_denial(text: &str) -> bool {
    let lower = format!(" {} ", text.to_lowercase());
    [
        " not ", " never ", " no ", " none ", " cannot ", " isn't ", " aren't ", " don't ",
    ]
    .iter()
    .any(|cue| lower.contains(cue))
}
