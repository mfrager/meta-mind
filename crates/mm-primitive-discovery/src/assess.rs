//! Assessment protocol: deterministic pre-filter, then per-candidate
//! `assess`. Assessment cost is metered as composition, never execution.

use mm_primitive_core::{PrimitiveDescriptor, RelevanceAssessment};

/// Deterministic pre-filter (family/constraint/availability) before any
/// model call.
#[derive(Debug, Default)]
pub struct DeterministicPrefilter;

impl DeterministicPrefilter {
    /// True when `descriptor` survives the filter for `query`.
    #[must_use]
    pub fn passes(&self, descriptor: &PrimitiveDescriptor, query: &str) -> bool {
        if descriptor.withdrawn {
            return false;
        }
        if query.trim().is_empty() {
            return true;
        }
        let haystack = format!(
            "{} {} {}",
            descriptor.name, descriptor.description, descriptor.interface.capability
        )
        .to_lowercase();
        query
            .split_whitespace()
            .any(|term| haystack.contains(&term.to_lowercase()))
    }
}

/// One-shot assessor trait (family crates implement the model side).
pub trait Assessor: Send + Sync {
    /// Assess one candidate. Must not activate it (O7).
    fn assess(&self, descriptor: &PrimitiveDescriptor, query: &str) -> RelevanceAssessment;
}

/// Batch assessor with a cap (`discovery.max_assessments_per_task=200`).
#[derive(Debug)]
pub struct BatchAssessor<A: Assessor> {
    inner: A,
    /// Max candidates per query.
    pub max_assessments: usize,
    /// Metered assessment calls (composition cost).
    pub assessed: usize,
}

impl<A: Assessor> BatchAssessor<A> {
    /// New batch assessor.
    #[must_use]
    pub fn new(inner: A, max_assessments: usize) -> Self {
        Self {
            inner,
            max_assessments,
            assessed: 0,
        }
    }

    /// Assess up to `max_assessments` candidates.
    pub fn assess_batch(
        &mut self,
        candidates: &[PrimitiveDescriptor],
        query: &str,
    ) -> Vec<RelevanceAssessment> {
        let mut out = Vec::new();
        for descriptor in candidates.iter().take(self.max_assessments) {
            out.push(self.inner.assess(descriptor, query));
            self.assessed += 1;
        }
        out
    }
}

/// Fixture assessor: applicable when the capability mentions the query.
#[derive(Debug, Default)]
pub struct FixtureAssessor;

impl Assessor for FixtureAssessor {
    fn assess(&self, descriptor: &PrimitiveDescriptor, query: &str) -> RelevanceAssessment {
        let haystack =
            format!("{} {}", descriptor.name, descriptor.interface.capability).to_lowercase();
        let applicable = query
            .split_whitespace()
            .any(|term| haystack.contains(&term.to_lowercase()));
        RelevanceAssessment {
            primitive_id: descriptor.id,
            applicable,
            proposed_use: if applicable {
                format!("use {} for {query}", descriptor.name)
            } else {
                format!("{} does not cover {query}", descriptor.name)
            },
            prerequisites: vec![],
            expected_outputs: vec![],
            uncertainty: if applicable { 0.1 } else { 0.9 },
            evidence: vec![],
        }
    }
}
