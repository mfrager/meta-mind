//! Batched self-advertisement (§4 P10 design 3): one call over the whole
//! library, chunked to respect context, merged deterministically.

use serde::{Deserialize, Serialize};

use crate::contract::MethodContract;

/// The goal to prove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    /// Rendered goal text.
    pub text: String,
    /// Head symbol (drives the pre-filter and grounding).
    pub head: String,
    /// Subterms the gate matches.
    pub subterms: Vec<String>,
    /// Domain tag, e.g. `nat`.
    pub domain: String,
}

/// Main or support nomination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Leads the proof.
    Main,
    /// Context only.
    Support,
}

impl Role {
    /// Tier for lexicographic ranking (Main first).
    #[must_use]
    pub fn tier(&self) -> u8 {
        match self {
            Role::Main => 0,
            Role::Support => 1,
        }
    }
}

/// One contract's bid to prove this goal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MethodProposal {
    /// Contract id.
    pub contract_id: String,
    /// Instantiated target, e.g. `forall n, P n`.
    pub target_instance: String,
    /// Concrete operation, e.g. `induction n`.
    pub action: String,
    /// Facts the proof needs.
    pub required_facts: Vec<String>,
    /// Verified-material ids cited.
    pub supporting_evidence: Vec<String>,
    /// Whether the contract offered itself as Main.
    pub offers: bool,
    /// Nominated role (gate may demote).
    pub role: Role,
    /// Self-assessed fit in `[0,1]`.
    pub score: f64,
}

/// The model seam: a resident assessor bids per contract. The deterministic
/// assessor below is the default stand-in; a real resident plugs in here.
pub trait Assessor {
    /// Bid for one contract on this goal.
    fn assess(&self, contract: &MethodContract, goal: &Goal) -> MethodProposal;
}

/// Deterministic heuristic assessor: head match + subterm overlap + cited
/// material. Scores are data, never auto-activation (O7).
#[derive(Debug, Clone, Default)]
pub struct DeterministicAssessor;

impl Assessor for DeterministicAssessor {
    fn assess(&self, contract: &MethodContract, goal: &Goal) -> MethodProposal {
        let head_hit = if contract.target.head == goal.head {
            0.5
        } else {
            0.0
        };
        let overlap = goal
            .subterms
            .iter()
            .filter(|sub| {
                contract
                    .target
                    .subterms
                    .iter()
                    .any(|pattern| pattern == *sub || sub.contains(pattern.as_str()))
            })
            .count();
        let overlap_score = (overlap as f64 * 0.15).min(0.3);
        let evidence: Vec<String> = contract
            .verified_material
            .iter()
            .map(|material| material.id.clone())
            .take(2)
            .collect();
        let evidence_score = if evidence.is_empty() { 0.0 } else { 0.2 };
        let score = (head_hit + overlap_score + evidence_score).min(1.0);
        let offers = head_hit > 0.0;
        MethodProposal {
            contract_id: contract.id.clone(),
            target_instance: format!("{} instance of {}", goal.text, contract.target.text),
            action: format!(
                "{} {}",
                contract.action.tactic,
                contract.action.args.join(" ")
            )
            .trim()
            .to_string(),
            required_facts: contract
                .preconditions
                .iter()
                .map(|pre| pre.predicate.clone())
                .collect(),
            supporting_evidence: evidence,
            offers,
            role: if offers { Role::Main } else { Role::Support },
            score,
        }
    }
}

/// Advertise over the whole library, chunked by `batch_size`, merged by
/// contract id so the output is independent of chunking.
pub fn advertise<A: Assessor>(
    library: &[MethodContract],
    goal: &Goal,
    assessor: &A,
    batch_size: usize,
) -> Vec<MethodProposal> {
    let batch = batch_size.max(1);
    let mut proposals = Vec::with_capacity(library.len());
    for chunk in library.chunks(batch) {
        let mut chunked: Vec<MethodProposal> = chunk
            .iter()
            .map(|contract| assessor.assess(contract, goal))
            .collect();
        proposals.append(&mut chunked);
    }
    proposals.sort_by(|a, b| a.contract_id.cmp(&b.contract_id));
    proposals
}
