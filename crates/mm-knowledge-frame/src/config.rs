//! `KnowledgeConfig`: the P8 config block, defaults from the plan.

use serde::{Deserialize, Serialize};

/// KnowledgeFrame tunables (host-set, model-read).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeConfig {
    /// Activation token budget `B` (default 24,000).
    pub activation_budget_tokens: usize,
    /// A region needs this many units to be activated whole; thinner
    /// regions are not split into fragments.
    pub region_min_units: usize,
    /// A unit must cite an existing span (`grounding.require_span`).
    pub grounding_require_span: bool,
    /// Block a rewrite that would lose a previously supported meaning.
    pub preservation_block_on_loss: bool,
    /// TaskLearn rounds before giving up (each round must make progress).
    pub tasklearn_max_rounds: u32,
    /// Wall timeout for the Python extraction job (ms).
    pub extraction_timeout_ms: u64,
    /// Direct-retrieval evidence cap, as a fraction of the budget in
    /// sixteenths (4 = 25%).
    pub evidence_budget_sixteenths: usize,
}

impl Default for KnowledgeConfig {
    fn default() -> Self {
        Self {
            activation_budget_tokens: 24_000,
            region_min_units: 3,
            grounding_require_span: true,
            preservation_block_on_loss: true,
            tasklearn_max_rounds: 5,
            extraction_timeout_ms: 120_000,
            evidence_budget_sixteenths: 4,
        }
    }
}

impl KnowledgeConfig {
    /// Token budget reserved for direct retrieval evidence.
    #[must_use]
    pub fn evidence_budget(&self) -> usize {
        self.activation_budget_tokens * self.evidence_budget_sixteenths / 16
    }
}
