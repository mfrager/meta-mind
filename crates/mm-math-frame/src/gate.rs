//! Commitment gate + tiered ranker + runoff (§4 P10 design 4–5).

use crate::advertise::{Goal, MethodProposal, Role};
use crate::contract::MethodContract;

/// Why a Main nomination was demoted (or kept).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateReason {
    /// Kept as Main.
    Kept,
    /// The contract never offered itself as Main.
    NotOffered,
    /// Target instance is not grounded in the goal.
    UngroundedTarget,
    /// Action names no concrete operation.
    VagueAction,
    /// No supporting evidence, or it cites unknown material.
    UnsupportedEvidence,
}

/// Grounded when the instance mentions the goal head or one of its subterms.
fn grounded(instance: &str, goal: &Goal) -> bool {
    if instance.trim().is_empty() {
        return false;
    }
    let lower = instance.to_lowercase();
    if !goal.head.is_empty() && lower.contains(&goal.head.to_lowercase()) {
        return true;
    }
    goal.subterms
        .iter()
        .any(|sub| !sub.is_empty() && lower.contains(&sub.to_lowercase()))
}

/// Gate one proposal: Main survives only with offer + grounded target +
/// concrete action + cited verified material.
#[must_use]
pub fn gate(
    proposal: &MethodProposal,
    contract: &MethodContract,
    goal: &Goal,
) -> (Role, GateReason) {
    if proposal.role != Role::Main {
        return (Role::Support, GateReason::Kept);
    }
    if !proposal.offers {
        return (Role::Support, GateReason::NotOffered);
    }
    if !grounded(&proposal.target_instance, goal) {
        return (Role::Support, GateReason::UngroundedTarget);
    }
    if !contract.action.is_concrete() {
        return (Role::Support, GateReason::VagueAction);
    }
    let tactic = proposal.action.split_whitespace().next().unwrap_or("");
    let vague = tactic.trim().is_empty()
        || matches!(
            tactic.to_lowercase().as_str(),
            "auto" | "solve" | "do_it" | "magic" | "prove_it" | "trivial"
        );
    if vague {
        return (Role::Support, GateReason::VagueAction);
    }
    let known: std::collections::BTreeSet<&str> = contract
        .verified_material
        .iter()
        .map(|material| material.id.as_str())
        .collect();
    if proposal.supporting_evidence.is_empty()
        || proposal
            .supporting_evidence
            .iter()
            .any(|id| !known.contains(id.as_str()))
    {
        return (Role::Support, GateReason::UnsupportedEvidence);
    }
    (Role::Main, GateReason::Kept)
}

/// Apply the gate to every proposal (matched by contract id).
pub fn apply_gate(
    proposals: &mut [MethodProposal],
    library: &[MethodContract],
    goal: &Goal,
) -> Vec<GateReason> {
    let by_id: std::collections::BTreeMap<&str, &MethodContract> = library
        .iter()
        .map(|contract| (contract.id.as_str(), contract))
        .collect();
    proposals
        .iter_mut()
        .map(|proposal| {
            let (role, reason) = by_id
                .get(proposal.contract_id.as_str())
                .map(|contract| gate(proposal, contract, goal))
                .unwrap_or((Role::Support, GateReason::UnsupportedEvidence));
            proposal.role = role;
            reason
        })
        .collect()
}

/// Tiered ranking: role tier, then score descending, then stable id.
pub fn rank(proposals: &mut [MethodProposal]) {
    proposals.sort_by(|a, b| {
        a.role
            .tier()
            .cmp(&b.role.tier())
            .then(
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(a.contract_id.cmp(&b.contract_id))
    });
}

/// Subterm coverage used by runoff re-examination.
fn coverage(proposal: &MethodProposal, goal: &Goal) -> usize {
    let lower = proposal.target_instance.to_lowercase();
    goal.subterms
        .iter()
        .filter(|sub| !sub.is_empty() && lower.contains(&sub.to_lowercase()))
        .count()
}

/// Optional runoff: re-examine adjacent pairs in the top `top_n`; the lower
/// proposal swaps above only on strictly better subterm coverage.
/// Returns the swap count (budget-bounded by `top_n`).
pub fn runoff(proposals: &mut [MethodProposal], goal: &Goal, top_n: usize) -> usize {
    let bound = top_n.min(proposals.len()).min(10.max(top_n));
    let mut swaps = 0usize;
    let mut index = 0usize;
    while index + 1 < bound.min(proposals.len()) && swaps < top_n.max(1) {
        let (upper, lower) = (
            coverage(&proposals[index], goal),
            coverage(&proposals[index + 1], goal),
        );
        if lower > upper {
            proposals.swap(index, index + 1);
            swaps += 1;
            if index > 0 {
                index -= 1;
                continue;
            }
        }
        index += 1;
    }
    swaps
}
