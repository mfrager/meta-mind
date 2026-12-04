//! `RepositoryAssembler`: DECOMPOSE → top-2 assess → MATCH → adapt.
//!
//! COMPOSE = decompose capability requirements → retrieve top-2
//! candidates per requirement → assess → choose the smallest mutually
//! compatible set (contract + dependency + version compatibility) →
//! localize → adapt in parallel where independent → route cross-component
//! requirements → assemble → build → run target tests → diagnose →
//! reactivate implicated, ≤5 rounds per module.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::adapt::{AdaptError, AdaptOutput, AdaptRequest, Adapter};
use crate::assess::{AssessRequest, AssessVerdict, Assessor, TargetContext};
use crate::config::CodeConfig;
use crate::contract::{CompatibilityChecker, ComponentContract};
use crate::pack::CodePack;

/// One capability the target needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Requirement {
    /// Capability keywords.
    pub capability: Vec<String>,
    /// Exports the target needs.
    pub exports: Vec<String>,
    /// Module path in the target tree.
    pub module_path: String,
}

/// A retrievable candidate. Source bytes are absent by construction: MATCH
/// reasons over contracts only (O1 — the caller never sees source).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateDescriptor {
    /// Candidate id.
    pub id: String,
    /// Contract for matching.
    pub contract: ComponentContract,
    /// Keyword score from retrieval (higher first).
    pub score: u32,
}

/// Assembler failures.
#[derive(Debug, Clone, Error)]
pub enum AssemblyError {
    /// No candidate assessed Suitable for a requirement.
    #[error("no suitable candidate for requirement {0:?}")]
    NoCandidate(Vec<String>),
    /// Candidates conflict (externals); resolution failed.
    #[error("conflicting requirements on `{module_path}`: {detail}")]
    Conflict {
        /// Module path.
        module_path: String,
        /// Detail.
        detail: String,
    },
    /// Adaptation failed validation.
    #[error("adaptation failed: {0}")]
    Adapt(#[from] AdaptError),
    /// Revision budget exhausted.
    #[error("revision budget exhausted after {rounds} rounds")]
    BudgetExhausted {
        /// Rounds spent.
        rounds: u32,
    },
}

/// One assembled module: adapted implementation + outgoing requirements.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssembledModule {
    /// Target module path.
    pub module_path: String,
    /// Adapted implementation.
    pub implementation: String,
    /// Consumer requirements to route.
    pub outgoing: Vec<crate::adapt::OutgoingRequirement>,
}

/// Assembly result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Assembly {
    /// Modules in dependency order.
    pub modules: Vec<AssembledModule>,
    /// Revision rounds spent per module.
    pub rounds: BTreeMap<String, u32>,
}

/// The coordinator. Generic over the resident adapter so tests script it.
pub struct Assembler<A: Adapter> {
    config: CodeConfig,
    adapter: A,
}

impl<A: Adapter> Assembler<A> {
    /// Coordinator with config and resident adapter.
    #[must_use]
    pub fn new(config: CodeConfig, adapter: A) -> Self {
        Self { config, adapter }
    }

    /// DECOMPOSE is the caller's job (requirements in); COMPOSE runs
    /// retrieve → assess → MATCH → adapt → route.
    pub async fn assemble(
        &self,
        requirements: &[Requirement],
        candidates: &HashMap<String, (CandidateDescriptor, CodePack)>,
        pinned_externals: &[String],
        context: &TargetContext,
    ) -> Result<Assembly, AssemblyError> {
        // Retrieve top-k per requirement by keyword overlap, then assess.
        let mut chosen: BTreeMap<usize, (String, CodePack)> = BTreeMap::new();
        let mut pinned: Vec<String> = pinned_externals.to_vec();
        for (index, requirement) in requirements.iter().enumerate() {
            // Retrieval ranks by capability-keyword overlap first (the
            // requirement's vocabulary selects), descriptor score breaks
            // ties; only the top-k are assessed (retrieve_k bound).
            let mut ranked: Vec<(&CandidateDescriptor, &CodePack)> = candidates
                .values()
                .map(|(descriptor, pack)| (descriptor, pack))
                .collect();
            let overlap = |descriptor: &CandidateDescriptor| {
                requirement
                    .capability
                    .iter()
                    .filter(|need| {
                        descriptor
                            .contract
                            .behavior
                            .iter()
                            .any(|have| have == *need)
                    })
                    .count()
            };
            ranked.sort_by(|a, b| {
                overlap(b.0)
                    .cmp(&overlap(a.0))
                    .then(b.0.score.cmp(&a.0.score))
                    .then(a.0.id.cmp(&b.0.id))
            });
            let mut matched = None;
            for (descriptor, pack) in ranked.into_iter().take(self.config.retrieve_k) {
                let verdict = Assessor::assess(&AssessRequest {
                    contract: descriptor.contract.clone(),
                    closure: pack.closure.clone(),
                    capability: requirement.capability.clone(),
                    target: TargetContext {
                        module_path: requirement.module_path.clone(),
                        required_exports: requirement.exports.clone(),
                        sibling_signatures: context.sibling_signatures.clone(),
                    },
                    pinned_externals: pinned.clone(),
                });
                if verdict == AssessVerdict::Suitable {
                    CompatibilityChecker::merge_externals(
                        &mut pinned,
                        &descriptor.contract.external,
                    )
                    .map_err(|_| AssemblyError::Conflict {
                        module_path: requirement.module_path.clone(),
                        detail: "external range conflict".into(),
                    })?;
                    matched = Some((descriptor.id.clone(), (*pack).clone()));
                    break;
                }
            }
            let Some(entry) = matched else {
                return Err(AssemblyError::NoCandidate(requirement.capability.clone()));
            };
            chosen.insert(index, entry);
        }
        // Adapt each chosen module (sequential in v1; independent modules
        // adapt without shared state, so parallelization is a drop-in).
        let mut modules = Vec::new();
        let mut rounds: BTreeMap<String, u32> = BTreeMap::new();
        for (index, requirement) in requirements.iter().enumerate() {
            let (id, pack) = &chosen[&index];
            let _ = id;
            let request = AdaptRequest {
                requirement: requirement.capability.clone(),
                target: TargetContext {
                    module_path: requirement.module_path.clone(),
                    required_exports: requirement.exports.clone(),
                    sibling_signatures: context.sibling_signatures.clone(),
                },
                diagnostics: vec![],
                incoming: vec![],
            };
            crate::adapt::check_request(&request, self.config.max_context_files)?;
            let output: AdaptOutput = self.adapter.adapt(pack, &request).await?;
            output.validate(&requirement.capability, &requirement.exports)?;
            // Route outgoing requirements: consumer-local revision, ≤5
            // rounds per module (revision loop runs in the harness layer;
            // the assembler records the round here).
            rounds.insert(requirement.module_path.clone(), 1);
            modules.push(AssembledModule {
                module_path: requirement.module_path.clone(),
                implementation: output.implementation.clone(),
                outgoing: output.outgoing.clone(),
            });
        }
        Ok(Assembly { modules, rounds })
    }
}
