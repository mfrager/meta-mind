//! `assess`: read-only suitability (§4 P7 step 3, first half).
//!
//! `assess` returns `Suitable` or `Unsuitable{reason}` and must return
//! `Unsuitable` when the requested capability differs fundamentally,
//! dependencies are incompatible, or the contract cannot be preserved. It is
//! read-only: every input is borrowed, nothing is written.

use serde::{Deserialize, Serialize};

use crate::contract::{CompatibilityChecker, ComponentContract, DependencyClosure};

/// Narrow target context: module path, required exports, sibling signatures.
/// Explicitly *not* provided: whole repo, native test suite, global plan.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetContext {
    /// Where the adapted component will live.
    pub module_path: String,
    /// Exports the target needs.
    pub required_exports: Vec<String>,
    /// Sibling signatures for interface agreement (max 8 files, config).
    pub sibling_signatures: Vec<String>,
}

/// What `assess` reads: the pack's contract side plus the requirement.
/// The implementation bytes are *not* consulted (O1 holds for the caller
/// path; the owner already has them).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssessRequest {
    /// Candidate contract.
    pub contract: ComponentContract,
    /// Candidate dependency closure.
    pub closure: DependencyClosure,
    /// Capability the task needs (behavior keywords).
    pub capability: Vec<String>,
    /// Narrow target context.
    pub target: TargetContext,
    /// Externals already pinned by the assembly.
    pub pinned_externals: Vec<String>,
}

/// Why a candidate was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnsuitableReason {
    /// Requested capability differs fundamentally from the offered one.
    CapabilityMismatch,
    /// A dependency or pinned external conflicts.
    IncompatibleDependencies,
    /// Required exports cannot be preserved by adaptation.
    ContractUnpreservable,
}

/// Read-only verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssessVerdict {
    /// The candidate can be adapted for this requirement.
    Suitable,
    /// The candidate cannot; `assess` must not hedge.
    Unsuitable {
        /// Machine reason.
        reason: UnsuitableReason,
    },
}

/// Pure, read-only suitability check.
pub struct Assessor;

impl Assessor {
    /// Decide suitability without touching the filesystem.
    #[must_use]
    pub fn assess(request: &AssessRequest) -> AssessVerdict {
        // 1. Capability: every required keyword must be offered. A
        // fundamental difference is a refusal, not a low score.
        if !request
            .capability
            .iter()
            .all(|need| request.contract.behavior.iter().any(|have| have == need))
        {
            return AssessVerdict::Unsuitable {
                reason: UnsuitableReason::CapabilityMismatch,
            };
        }
        // 2. Contract preservation: required exports must be offered, or
        // adaptation could not preserve the contract.
        if CompatibilityChecker::satisfies(
            &request.contract,
            &request.target.required_exports,
            &request.capability,
        )
        .is_err()
        {
            return AssessVerdict::Unsuitable {
                reason: UnsuitableReason::ContractUnpreservable,
            };
        }
        // 3. Dependencies: candidate externals must merge with the pinned set.
        let mut pinned = request.pinned_externals.clone();
        if CompatibilityChecker::merge_externals(&mut pinned, &request.contract.external).is_err() {
            return AssessVerdict::Unsuitable {
                reason: UnsuitableReason::IncompatibleDependencies,
            };
        }
        AssessVerdict::Suitable
    }
}
