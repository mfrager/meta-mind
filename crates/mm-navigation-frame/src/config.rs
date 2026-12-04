//! `NavConfig`: the P9 config block. Defaults are the plan's §4 P9 values;
//! the partition bounds are the derived defaults the plan leaves to the
//! implementation (bounded territory size and depth, 9.1).

use serde::{Deserialize, Serialize};

/// NavigationFrame tunables (host-set, model-read).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NavConfig {
    /// `nav.rho`: routings allowed per initial need.
    pub rho: usize,
    /// `nav.stall_attempts`: empty/no-progress attempts before recovery.
    pub stall_attempts: u32,
    /// `nav.route_candidates`: stage-1 candidate bound handed to stage 2.
    pub route_candidates: usize,
    /// `nav.max_workers`: distinct workers one query may activate.
    pub max_workers: usize,
    /// `nav.max_need_expansion`: evidence-revealed needs per parent need.
    pub max_need_expansion: usize,
    /// `nav.synthesis.require_support`: never emit an unsupported claim.
    pub require_support: bool,
    /// Maximum characters in one territory unless a single item is larger.
    pub max_territory_size: usize,
    /// Maximum path depth the partitioner descends before chunking.
    pub max_territory_depth: u32,
    /// Passages one worker may return / inspect per call.
    pub worker_action_budget: usize,
    /// Evidence units one worker report may carry.
    pub max_evidence_per_report: usize,
    /// Suggested needs one report may contribute.
    pub max_suggested_needs: usize,
    /// Content coverage a report needs to count as resolved.
    pub resolve_threshold: f64,
    /// Enable the fallback recovery arm (general search with provenance).
    pub fallback_enabled: bool,
    /// Wall timeout for the Python index job (ms).
    pub index_timeout_ms: u64,
    /// Wall-clock budget for one search (ms).
    pub max_wall_ms: u64,
}

impl Default for NavConfig {
    fn default() -> Self {
        Self {
            rho: 3,
            stall_attempts: 2,
            route_candidates: 8,
            max_workers: 32,
            max_need_expansion: 3,
            require_support: true,
            max_territory_size: 12_000,
            max_territory_depth: 4,
            worker_action_budget: 6,
            max_evidence_per_report: 4,
            max_suggested_needs: 3,
            resolve_threshold: 0.6,
            fallback_enabled: true,
            index_timeout_ms: 120_000,
            max_wall_ms: 600_000,
        }
    }
}

impl NavConfig {
    /// Total routing budget for a query with `demand` initial needs.
    #[must_use]
    pub fn routing_budget(&self, demand: usize) -> usize {
        self.rho.saturating_mul(demand.max(1))
    }
}
