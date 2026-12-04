//! Discovery service: retrieval, whole-library, hybrid.

use mm_primitive_core::{PrimitiveDescriptor, PrimitiveId};

use crate::assess::{Assessor, DeterministicPrefilter, FixtureAssessor};
use crate::index::{InMemoryIndex, RetrievalIndex};
use crate::metrics::QueryMetrics;

/// Discovery mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscoveryMode {
    /// Similarity retrieval only.
    #[default]
    Retrieval,
    /// Whole-library assessment (escapes the Prop. 3.3 ceiling).
    WholeLibrary,
    /// Retrieval then assess the union.
    Hybrid,
}

/// Discovery over one registry snapshot.
#[derive(Debug, Default)]
pub struct DiscoveryService {
    index: InMemoryIndex,
    prefilter: DeterministicPrefilter,
    /// Descriptors backing the current index.
    pub descriptors: Vec<PrimitiveDescriptor>,
}

impl DiscoveryService {
    /// Empty service.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuild the index (versioned; evaluations pin the index used).
    pub fn rebuild(&mut self, descriptors: Vec<PrimitiveDescriptor>) {
        self.index.rebuild(descriptors.clone());
        self.descriptors = descriptors;
    }

    /// Discover candidates for `query` in `mode`, returning compact
    /// records plus per-query metrics.
    #[must_use]
    pub fn discover(
        &self,
        query: &str,
        mode: DiscoveryMode,
        top_m: usize,
    ) -> (Vec<PrimitiveDescriptor>, QueryMetrics) {
        let assessor = FixtureAssessor;
        match mode {
            DiscoveryMode::Retrieval => {
                let hits = self.index.retrieve(query, top_m);
                let ranked = self.ranked(&hits);
                let metrics = QueryMetrics {
                    candidates: hits.len(),
                    assessed: 0,
                    assessment_cost: 0,
                    ..QueryMetrics::default()
                };
                (ranked, metrics)
            }
            DiscoveryMode::WholeLibrary => {
                let prefiltered: Vec<PrimitiveDescriptor> = self
                    .descriptors
                    .iter()
                    .filter(|descriptor| self.prefilter.passes(descriptor, query))
                    .cloned()
                    .collect();
                let assessed = self.assess_all(&assessor, &prefiltered, query);
                let metrics = QueryMetrics {
                    candidates: prefiltered.len(),
                    assessed: assessed.len(),
                    assessment_cost: assessed.len() as u64,
                    ..QueryMetrics::default()
                };
                (assessed, metrics)
            }
            DiscoveryMode::Hybrid => {
                let hits = self.index.retrieve(query, top_m);
                let mut ranked = self.ranked(&hits);
                let prefiltered: Vec<PrimitiveDescriptor> = self
                    .descriptors
                    .iter()
                    .filter(|descriptor| self.prefilter.passes(descriptor, query))
                    .cloned()
                    .collect();
                for descriptor in self.assess_all(&assessor, &prefiltered, query) {
                    if !ranked.iter().any(|existing| existing.id == descriptor.id) {
                        ranked.push(descriptor);
                    }
                    if ranked.len() >= top_m {
                        break;
                    }
                }
                let metrics = QueryMetrics {
                    candidates: hits.len() + prefiltered.len(),
                    assessed: prefiltered.len().min(200),
                    assessment_cost: prefiltered.len().min(200) as u64,
                    ..QueryMetrics::default()
                };
                (ranked, metrics)
            }
        }
    }

    fn ranked(&self, hits: &[crate::index::ScoredHit]) -> Vec<PrimitiveDescriptor> {
        let mut out = Vec::new();
        for hit in hits {
            if let Some(descriptor) = self.find(hit.id) {
                out.push(descriptor);
            }
        }
        out
    }

    fn assess_all<A: Assessor>(
        &self,
        assessor: &A,
        candidates: &[PrimitiveDescriptor],
        query: &str,
    ) -> Vec<PrimitiveDescriptor> {
        candidates
            .iter()
            .filter(|descriptor| assessor.assess(descriptor, query).applicable)
            .cloned()
            .collect()
    }

    fn find(&self, id: PrimitiveId) -> Option<PrimitiveDescriptor> {
        self.descriptors
            .iter()
            .find(|descriptor| descriptor.id == id)
            .cloned()
    }
}
