//! Retrieval adapter (`RetrievalIndex`) + FTS implementation.

use mm_primitive_core::{PrimitiveDescriptor, PrimitiveId};

/// One scored retrieval hit.
#[derive(Debug, Clone)]
pub struct ScoredHit {
    /// Primitive id.
    pub id: PrimitiveId,
    /// Score (higher is better).
    pub score: f32,
}

/// Retrieval over descriptors. Implementations must never open blobs.
pub trait RetrievalIndex: Send + Sync + std::fmt::Debug {
    /// Return up to `top_m` hits for `query`.
    fn retrieve(&self, query: &str, top_m: usize) -> Vec<ScoredHit>;
}

/// Simple substring FTS over name/description/capability. Deterministic,
/// blob-free, and fast enough for the 10k p95 gate.
#[derive(Debug, Default)]
pub struct InMemoryIndex {
    entries: Vec<PrimitiveDescriptor>,
}

impl InMemoryIndex {
    /// Empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuild from descriptors (search indexes are versioned; evaluations
    /// pin the index they used).
    pub fn rebuild(&mut self, descriptors: Vec<PrimitiveDescriptor>) {
        self.entries = descriptors;
    }
}

impl RetrievalIndex for InMemoryIndex {
    fn retrieve(&self, query: &str, top_m: usize) -> Vec<ScoredHit> {
        let query = query.to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let mut scored: Vec<ScoredHit> = Vec::new();
        for descriptor in &self.entries {
            if descriptor.withdrawn {
                continue;
            }
            let haystack = format!(
                "{} {} {}",
                descriptor.name, descriptor.description, descriptor.interface.capability
            )
            .to_lowercase();
            let mut score = 0.0;
            for term in &terms {
                if haystack.contains(*term) {
                    score += 1.0;
                }
            }
            if descriptor.name.to_lowercase().contains(&query) {
                score += 2.0;
            }
            if score > 0.0 {
                scored.push(ScoredHit {
                    id: descriptor.id,
                    score,
                });
            }
        }
        scored.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        scored.truncate(top_m);
        scored
    }
}
