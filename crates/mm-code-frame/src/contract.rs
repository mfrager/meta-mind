//! `ComponentContract` serializer + compatibility checker (§4 P7 step 2).
//!
//! The contract is what MATCH reasons over: exports, behavior keywords,
//! module path, dependency ranges. The implementation is never consulted
//! during matching (O1).

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// What the component promises its consumers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentContract {
    /// Exported symbol names (`fn:format_id`, `struct:User`, ...).
    pub exports: Vec<String>,
    /// Behavior keywords describing the capability (`alias-migration`, ...).
    pub behavior: Vec<String>,
    /// Module path in the donor tree (`src/api.rs`).
    pub module_path: String,
    /// External crates with semver-ish ranges (`serde:^1`).
    pub external: Vec<String>,
}

/// Internal + external dependency closure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyClosure {
    /// In-repo paths this component needs.
    pub internal: Vec<String>,
    /// External crates with ranges.
    pub external: Vec<String>,
}

/// Contract failure modes.
#[derive(Debug, Clone, Error)]
pub enum ContractError {
    /// Required export missing from the candidate.
    #[error("missing export `{export}` (requires {required_by})")]
    MissingExport {
        /// Export the requirement needs.
        export: String,
        /// Requirement that needs it.
        required_by: String,
    },
    /// External range conflict.
    #[error("external conflict on `{crate_name}`: `{have}` vs `{need}`")]
    ExternalConflict {
        /// Crate name.
        crate_name: String,
        /// Range the set already pins.
        have: String,
        /// Range the candidate needs.
        need: String,
    },
    /// Capability mismatch.
    #[error("behavior mismatch: needs {need:?}, offers {have:?}")]
    BehaviorMismatch {
        /// Required behavior keywords.
        need: Vec<String>,
        /// Offered behavior keywords.
        have: Vec<String>,
    },
}

/// Deterministic compatibility: exports, behavior overlap, and external
/// ranges must all agree before two components share an assembly.
pub struct CompatibilityChecker;

impl CompatibilityChecker {
    /// True when `candidate` satisfies a requirement for `exports` +
    /// `behavior`. Every required behavior keyword must be offered.
    pub fn satisfies(
        candidate: &ComponentContract,
        exports: &[String],
        behavior: &[String],
    ) -> Result<(), ContractError> {
        for export in exports {
            if !candidate.exports.iter().any(|offered| offered == export) {
                return Err(ContractError::MissingExport {
                    export: export.clone(),
                    required_by: behavior.join("+"),
                });
            }
        }
        if !behavior
            .iter()
            .all(|need| candidate.behavior.iter().any(|have| have == need))
        {
            return Err(ContractError::BehaviorMismatch {
                need: behavior.to_vec(),
                have: candidate.behavior.clone(),
            });
        }
        Ok(())
    }

    /// Merge `candidate` externals into `pinned`; conflicting ranges fail.
    pub fn merge_externals(
        pinned: &mut Vec<String>,
        candidate: &[String],
    ) -> Result<(), ContractError> {
        for need in candidate {
            let (name, range) = split_range(need);
            if let Some(have) = pinned.iter().find(|entry| split_range(entry).0 == name) {
                if split_range(have).1 != range {
                    return Err(ContractError::ExternalConflict {
                        crate_name: name.to_string(),
                        have: have.clone(),
                        need: need.clone(),
                    });
                }
            } else {
                pinned.push(need.clone());
            }
        }
        Ok(())
    }

    /// Canonical JSON for golden snapshots and hashing.
    #[must_use]
    pub fn canonical(contract: &ComponentContract) -> String {
        Self::canonical_pretty(contract)
    }

    /// Pretty canonical JSON (prompt embedding).
    #[must_use]
    pub fn canonical_pretty(contract: &ComponentContract) -> String {
        let mut sorted = contract.clone();
        sorted.exports.sort();
        sorted.behavior.sort();
        sorted.external.sort();
        serde_json::to_string_pretty(&sorted).expect("contract serializes")
    }
}

fn split_range(entry: &str) -> (&str, &str) {
    entry.split_once(':').unwrap_or((entry, "*"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatible_set_merges() {
        let mut pinned = vec!["serde:^1".into()];
        CompatibilityChecker::merge_externals(&mut pinned, &["tokio:^1".into()]).unwrap();
        assert_eq!(pinned.len(), 2);
        CompatibilityChecker::merge_externals(&mut pinned, &["serde:^1".into()]).unwrap();
        assert_eq!(pinned.len(), 2);
    }

    #[test]
    fn range_conflict_fails() {
        let mut pinned = vec!["serde:^1".into()];
        let err = CompatibilityChecker::merge_externals(&mut pinned, &["serde:^2".into()])
            .expect_err("conflict");
        assert!(matches!(err, ContractError::ExternalConflict { .. }));
    }
}
