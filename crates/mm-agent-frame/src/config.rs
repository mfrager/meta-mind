//! `AgentConfig`: the P12 config block (§4 P12 Config).

use serde::{Deserialize, Serialize};

/// AgentFrame tunables (host-set, model-read).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentConfig {
    /// `agent.patterns.review.max_iters` (default 3).
    pub review_max_iters: u32,
    /// `agent.patterns.voting.solvers` (default 3).
    pub voting_solvers: usize,
    /// `agent.organizer.pool_top_k` (default 5).
    pub organizer_pool_top_k: usize,
    /// `revision.budget` (default 3).
    pub revision_budget: u32,
    /// `publish.require_independent_validation` (default true).
    pub publish_require_independent_validation: bool,
    /// `autonomy.default` (default minimal).
    pub autonomy_default: String,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            review_max_iters: 3,
            voting_solvers: 3,
            organizer_pool_top_k: 5,
            revision_budget: 3,
            publish_require_independent_validation: true,
            autonomy_default: "minimal".into(),
        }
    }
}
