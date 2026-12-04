//! Prove flow: filter → advertise → gate → rank → runoff → Lean loop.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::advertise::{advertise, Assessor, Goal, MethodProposal};
use crate::config::MathConfig;
use crate::contract::MethodContract;
use crate::gate::{apply_gate, rank, runoff};
use crate::lean::{LeanError, LeanRunner};
use crate::repair::{prove_with_repair, ProofAttempt};
use crate::telemetry::{MathEvent, Telemetry};

/// Hash helper shared with the RDF S5 claim.
#[must_use]
pub fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Report for one goal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProveReport {
    /// Goal text.
    pub goal: String,
    /// Ranked contract ids, best first.
    pub ranked: Vec<String>,
    /// Contract selected for the Lean loop (if any).
    pub selected: Option<String>,
    /// Runoff swaps.
    pub swaps: usize,
    /// Proof outcome.
    pub attempt: Option<ProofAttempt>,
    /// Telemetry.
    pub telemetry: Telemetry,
}

/// Coordinator: deterministic selection, kernel-decided success.
#[derive(Debug, Clone)]
pub struct MathCoordinator {
    config: MathConfig,
}

impl MathCoordinator {
    /// New coordinator.
    #[must_use]
    pub fn new(config: MathConfig) -> Self {
        Self { config }
    }

    /// Prove `goal`: advertise the whole (prefiltered) library, gate, rank,
    /// runoff, then run the Lean loop on the top contract.
    pub async fn prove<A: Assessor, R: LeanRunner>(
        &self,
        library: &[MethodContract],
        goal: &Goal,
        assessor: &A,
        runner: &mut R,
        repair: impl FnMut(&str, &[crate::lean::LeanDiagnostic]) -> String,
    ) -> Result<ProveReport, LeanError> {
        let filtered = crate::filter::domain_prefilter(library, goal);
        let owned: Vec<MethodContract> = filtered.into_iter().cloned().collect();
        let mut proposals: Vec<MethodProposal> =
            advertise(&owned, goal, assessor, self.config.selection_batch);
        let main_before = proposals
            .iter()
            .filter(|proposal| proposal.role == crate::advertise::Role::Main)
            .count();
        let support_before = proposals.len().saturating_sub(main_before);
        let mut telemetry = Telemetry::new();
        telemetry.record(MathEvent::Advertise {
            contracts: owned.len(),
            main_offers: main_before,
            support_offers: support_before,
        });
        let reasons = apply_gate(&mut proposals, &owned, goal);
        let demotions = reasons
            .iter()
            .filter(|reason| **reason != crate::gate::GateReason::Kept)
            .count();
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for reason in &reasons {
            *counts.entry(format!("{reason:?}")).or_default() += 1;
        }
        let summary = counts
            .iter()
            .map(|(kind, count)| format!("{kind}={count}"))
            .collect::<Vec<_>>()
            .join(";");
        telemetry.record(MathEvent::Gate {
            demotions,
            reasons: summary,
        });
        rank(&mut proposals);
        let mut ranked = proposals.clone();
        let swaps = runoff(&mut ranked, goal, self.config.runoff_top);
        telemetry.record(MathEvent::Rank {
            top_ids: ranked
                .iter()
                .take(5)
                .map(|proposal| proposal.contract_id.clone())
                .collect(),
            runoff_swaps: swaps,
        });
        let ranked_ids = ranked
            .iter()
            .map(|proposal| proposal.contract_id.clone())
            .collect::<Vec<_>>();
        let Some(top) = ranked.first() else {
            return Ok(ProveReport {
                goal: goal.text.clone(),
                ranked: Vec::new(),
                selected: None,
                swaps,
                attempt: None,
                telemetry,
            });
        };
        let Some(contract) = owned
            .iter()
            .find(|candidate| candidate.id == top.contract_id)
        else {
            return Ok(ProveReport {
                goal: goal.text.clone(),
                ranked: ranked_ids,
                selected: None,
                swaps,
                attempt: None,
                telemetry,
            });
        };
        let initial = if contract.scaffold_source.trim().is_empty() {
            format!("-- {} closes {}\n", contract.id, goal.text)
        } else {
            contract.scaffold_source.clone()
        };
        let attempt =
            prove_with_repair(runner, &self.config, &contract.id, &initial, repair).await?;
        telemetry.record(MathEvent::Compile {
            attempt: attempt.compilations,
            errors: attempt.diagnostics.len(),
            succeeded: attempt.success,
        });
        for cheat in &attempt.cheats {
            telemetry.record(MathEvent::Cheat {
                kind: format!("{cheat:?}"),
            });
        }
        Ok(ProveReport {
            goal: goal.text.clone(),
            ranked: ranked_ids,
            selected: Some(contract.id.clone()),
            swaps,
            attempt: Some(attempt),
            telemetry,
        })
    }
}
