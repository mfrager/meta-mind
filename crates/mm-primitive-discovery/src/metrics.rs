//! Per-query `hit@m`, `recall@m`, assessment cost (Prop. 3.3 checks).

use mm_primitive_core::PrimitiveId;

/// Per-query discovery metrics.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QueryMetrics {
    /// Candidates retrieved.
    pub candidates: usize,
    /// Candidates assessed.
    pub assessed: usize,
    /// Metered composition cost (assessment calls).
    pub assessment_cost: u64,
    /// hit@m (1/0).
    pub hit_at_m: u8,
    /// recall@m (0.0–1.0).
    pub recall_at_m: f32,
}

/// 1 when any gold id appears in the top-`m` ranked ids.
#[must_use]
pub fn hit_at_m(ranked: &[PrimitiveId], gold: &[PrimitiveId], m: usize) -> u8 {
    let top: std::collections::HashSet<PrimitiveId> = ranked.iter().take(m).copied().collect();
    u8::from(gold.iter().any(|id| top.contains(id)))
}

/// Fraction of gold ids in the top-`m` ranked ids.
#[must_use]
pub fn recall_at_m(ranked: &[PrimitiveId], gold: &[PrimitiveId], m: usize) -> f32 {
    if gold.is_empty() {
        return 1.0;
    }
    let top: std::collections::HashSet<PrimitiveId> = ranked.iter().take(m).copied().collect();
    let found = gold.iter().filter(|id| top.contains(id)).count();
    found as f32 / gold.len() as f32
}
