//! Deterministic domain pre-filter (§4 P10 design 2a).
//!
//! Removes only contracts whose declared domain cannot apply; uncertain
//! contracts always stay. Below ~200 contracts it is a no-op so small
//! libraries advertise whole (no retrieval-ceiling escape hatch is needed).

use crate::advertise::Goal;
use crate::contract::MethodContract;

/// Below this size the filter is a pass-through.
pub const PREFILTER_PASSTHROUGH_LIMIT: usize = 200;

/// Keep contracts that may apply to `goal`.
#[must_use]
pub fn domain_prefilter<'a>(library: &'a [MethodContract], goal: &Goal) -> Vec<&'a MethodContract> {
    if library.len() <= PREFILTER_PASSTHROUGH_LIMIT {
        return library.iter().collect();
    }
    library
        .iter()
        .filter(|contract| {
            if contract.domain_uncertain {
                return true;
            }
            // Exclusion naming the goal head disqualifies.
            if !contract.exclusions.trim().is_empty()
                && !goal.head.is_empty()
                && contract.exclusions.contains(goal.head.as_str())
            {
                return false;
            }
            // Declared domains disjoint from the goal domain disqualify;
            // empty sides mean "unknown" and stay.
            if contract.domains.is_empty() || goal.domain.is_empty() {
                return true;
            }
            contract.domains.iter().any(|domain| domain == &goal.domain)
        })
        .collect()
}
