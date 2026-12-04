//! `NeedDrivenSearchCoordinator`: one need at a time, bounded routings (P9).
//!
//! The loop is `select → route → report → assess → update → recover`. It never
//! activates a worker without an unresolved need, never gives a need more than
//! `rho` routings, and records every routing so Prop. 3.1
//! (`|A_q| ≤ K(q) ≤ ρD(q)`) can be checked from the run, not from logs.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::card::WorkerCard;
use crate::config::NavConfig;
use crate::judge::ResolutionJudge;
use crate::need::{decompose, Attempt, InitialNeed, NeedError, NeedGraph, NeedUpdate, Resolution};
use crate::recovery::{RecoveryAction, RecoveryPlan, RecoveryPolicy, StallDetector};
use crate::router::{route, RouteDecider, RouteDecision, Stage1Router};
use crate::synthesis::{SynthesisReport, Synthesizer};
use crate::telemetry::{NavEvent, Telemetry};
use crate::worker::{
    EvidenceUnit, FallbackSearch, WorkerError, WorkerReport, WorkerRequest, WorkerSet,
};

/// A query and the needs it decomposes into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchRequest {
    /// Owning task.
    pub task: String,
    /// Verbatim query.
    pub query: String,
    /// Explicit needs; empty means use the default decomposition.
    pub needs: Vec<InitialNeed>,
}

impl SearchRequest {
    /// A request decomposed from the query.
    #[must_use]
    pub fn new(task: impl Into<String>, query: impl Into<String>) -> Self {
        Self {
            task: task.into(),
            query: query.into(),
            needs: Vec::new(),
        }
    }

    /// Use an explicit need decomposition.
    #[must_use]
    pub fn with_needs(mut self, needs: Vec<InitialNeed>) -> Self {
        self.needs = needs;
        self
    }

    /// Needs this request will seed, never empty.
    #[must_use]
    pub fn effective_needs(&self, max: usize) -> Vec<InitialNeed> {
        if !self.needs.is_empty() {
            return self.needs.clone();
        }
        decompose(&self.query, max)
            .into_iter()
            .map(InitialNeed::new)
            .collect()
    }
}

/// Demand instrumentation (P9 9.7): the quantities Prop. 3.1 bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemandRecord {
    /// Query.
    pub query: String,
    /// `D(q)`: needs decomposed from the query.
    pub demand: usize,
    /// `K(q)`: worker routings (including fallback).
    pub routings: usize,
    /// `|A_q|`: distinct workers activated.
    pub workers: usize,
    /// Evidence units collected.
    pub evidence_units: usize,
    /// Characters of evidence returned.
    pub cost_chars: usize,
    /// Recovery counts by action.
    pub recovery: BTreeMap<String, usize>,
}

impl DemandRecord {
    /// `|A_q| ≤ K(q) ≤ ρD(q)` on the recorded counters.
    #[must_use]
    pub fn inequality_holds(&self, rho: usize) -> bool {
        let by_demand = self.demand.saturating_mul(rho.max(1));
        self.workers <= self.routings && self.routings <= by_demand
    }

    /// Human-readable violations, empty when the bound holds.
    #[must_use]
    pub fn violations(&self, rho: usize) -> Vec<String> {
        let mut violations = Vec::new();
        if self.workers > self.routings {
            violations.push(format!(
                "activated workers {} exceed routings {}",
                self.workers, self.routings
            ));
        }
        let by_demand = self.demand.saturating_mul(rho.max(1));
        if self.routings > by_demand {
            violations.push(format!(
                "routings {} exceed rho*demand {}",
                self.routings, by_demand
            ));
        }
        violations
    }
}

/// Everything one search produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunReport {
    /// Query.
    pub query: String,
    /// Demand/activation counters.
    pub demand: DemandRecord,
    /// Final Need Graph.
    pub graph: NeedGraph,
    /// Evidence store, in arrival order.
    pub evidence: Vec<EvidenceUnit>,
    /// Synthesis with its support matrix.
    pub synthesis: SynthesisReport,
    /// Routing decisions with candidate lists.
    pub routes: Vec<RouteDecision>,
    /// Telemetry.
    pub telemetry: Telemetry,
    /// Why the loop stopped.
    pub stop_reason: String,
}

impl RunReport {
    /// Phase 4 verification of this run (Navigation profile).
    #[must_use]
    pub fn verify(&self) -> crate::verify::NavigationVerification {
        crate::verify::verify_navigation(&self.graph, &self.synthesis)
    }
}

/// Coordinator failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NavError {
    /// No workers registered.
    #[error("no workers are registered for this space")]
    NoWorkers,
    /// The graph rejected an update.
    #[error("need graph: {0}")]
    Need(#[from] NeedError),
    /// No fallback is wired but the policy asked for one.
    #[error("fallback requested without a fallback searcher")]
    MissingFallback,
}

#[derive(Debug, Clone, Copy, Default)]
struct NeedCounts {
    added: usize,
    refined: usize,
    merged: usize,
    resolved: usize,
    partial: usize,
    stalled: usize,
}

struct SearchState {
    graph: NeedGraph,
    evidence: Vec<EvidenceUnit>,
    evidence_index: BTreeMap<String, usize>,
    activated: BTreeSet<String>,
    routes: Vec<RouteDecision>,
    telemetry: Telemetry,
    counts: NeedCounts,
    recovery: BTreeMap<RecoveryAction, usize>,
    budget: usize,
    max_expansion: usize,
    max_suggested: usize,
    stop_reason: String,
}

impl SearchState {
    fn new(graph: NeedGraph, config: &NavConfig) -> Self {
        Self {
            budget: config.routing_budget(graph.initial_demand),
            graph,
            evidence: Vec::new(),
            evidence_index: BTreeMap::new(),
            activated: BTreeSet::new(),
            routes: Vec::new(),
            telemetry: Telemetry::new(),
            counts: NeedCounts::default(),
            recovery: BTreeMap::new(),
            max_expansion: config.max_need_expansion,
            max_suggested: config.max_suggested_needs,
            stop_reason: "no routable need".into(),
        }
    }

    fn ingest(&mut self, units: &[EvidenceUnit]) -> Vec<String> {
        let mut ids = Vec::new();
        for unit in units {
            if !self.evidence_index.contains_key(&unit.id) {
                self.evidence_index
                    .insert(unit.id.clone(), self.evidence.len());
                self.evidence.push(unit.clone());
            }
            ids.push(unit.id.clone());
        }
        ids
    }

    fn record_report(
        &mut self,
        need_id: &str,
        report: WorkerReport,
        judge: &dyn ResolutionJudge,
    ) -> Result<Resolution, NavError> {
        let need = self
            .graph
            .need(need_id)
            .ok_or_else(|| NeedError::UnknownNeed(need_id.to_string()))?
            .clone();
        let ids = self.ingest(&report.evidence);
        let mut accumulated: Vec<EvidenceUnit> = need
            .evidence
            .iter()
            .filter_map(|id| self.evidence_index.get(id))
            .map(|index| self.evidence[*index].clone())
            .collect();
        for unit in &report.evidence {
            if !accumulated.iter().any(|existing| existing.id == unit.id) {
                accumulated.push(unit.clone());
            }
        }
        let assessment = judge.assess(&need, &accumulated, &report);
        match assessment.resolution {
            Resolution::Resolved => {
                let update = NeedUpdate::Resolve {
                    id: need_id.to_string(),
                    evidence: ids,
                };
                match self.graph.apply(update, self.max_expansion) {
                    Ok(_) => self.counts.resolved += 1,
                    Err(NeedError::AlreadyResolved(_)) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Resolution::Partial => {
                let update = NeedUpdate::Partial {
                    id: need_id.to_string(),
                    evidence: ids,
                    progress: assessment.progress,
                    narrowed: None,
                };
                match self.graph.apply(update, self.max_expansion) {
                    Ok(_) => self.counts.partial += 1,
                    Err(NeedError::MissingEvidence(_)) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Resolution::Unresolved => {}
        }
        let routing = u32::try_from(self.graph.routings() + 1).unwrap_or(u32::MAX);
        self.graph.record_attempt(
            need_id,
            Attempt {
                routing,
                territory: report.territory.clone(),
                evidence: report.evidence.len(),
                progress: assessment.progress,
                actions: report.actions_used,
                empty: report.empty,
                resolution: assessment.resolution,
                rationale: assessment.rationale.clone(),
                recovery: None,
            },
        )?;
        if !report.territory.is_empty() && report.territory != "fallback" {
            self.activated.insert(report.territory.clone());
        }
        for suggestion in report.suggested_needs.iter().take(self.max_suggested) {
            let update = NeedUpdate::AddRevealed {
                parent: need_id.to_string(),
                description: suggestion.description.clone(),
                required: false,
            };
            match self.graph.apply(update, self.max_expansion) {
                Ok(_) => self.counts.added += 1,
                Err(NeedError::ExpansionExceeded(_))
                | Err(NeedError::DuplicateNeed(_))
                | Err(NeedError::EmptyDescription) => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.telemetry.record(NavEvent::Report {
            need: need_id.to_string(),
            evidence: report.evidence.len(),
            progress: assessment.progress,
        });
        Ok(assessment.resolution)
    }

    fn mark_recovery(&mut self, need_id: &str, action: RecoveryAction) {
        let count = {
            let entry = self.recovery.entry(action).or_insert(0);
            *entry += 1;
            *entry
        };
        if let Some(need) = self.graph.need_mut(need_id) {
            if let Some(last) = need.attempts.last_mut() {
                last.recovery = Some(action);
            }
        }
        self.telemetry.record(NavEvent::Recovery {
            action: action.as_str().to_string(),
            need: need_id.to_string(),
            count,
        });
    }

    fn demand(&self) -> DemandRecord {
        DemandRecord {
            query: String::new(),
            demand: self.graph.initial_demand,
            routings: self.graph.routings(),
            workers: self.activated.len(),
            evidence_units: self.evidence.len(),
            cost_chars: self
                .evidence
                .iter()
                .map(|unit| unit.text.chars().count())
                .sum(),
            recovery: self
                .recovery
                .iter()
                .map(|(action, count)| (action.as_str().to_string(), *count))
                .collect(),
        }
    }
}

/// The coordinator.
#[derive(Clone)]
pub struct NeedDrivenSearchCoordinator<'a> {
    /// Config.
    pub config: NavConfig,
    /// Resolution judge.
    pub judge: &'a dyn ResolutionJudge,
    /// Stage-2 decider.
    pub decider: &'a dyn RouteDecider,
    /// Workers, one per territory.
    pub workers: &'a WorkerSet,
    /// General search for the fallback move.
    pub fallback: Option<&'a dyn FallbackSearch>,
    /// Synthesizer.
    pub synthesizer: Synthesizer,
}

impl<'a> NeedDrivenSearchCoordinator<'a> {
    /// Build from the mandatory parts; no fallback until `with_fallback`.
    #[must_use]
    pub fn new(
        config: NavConfig,
        judge: &'a dyn ResolutionJudge,
        decider: &'a dyn RouteDecider,
        workers: &'a WorkerSet,
    ) -> Self {
        Self {
            synthesizer: Synthesizer {
                require_support: config.require_support,
                ..Synthesizer::default()
            },
            config,
            judge,
            decider,
            workers,
            fallback: None,
        }
    }

    /// Wire a fallback searcher.
    #[must_use]
    pub fn with_fallback(mut self, fallback: &'a dyn FallbackSearch) -> Self {
        self.fallback = Some(fallback);
        self
    }

    /// Run one query.
    pub async fn search(&self, request: SearchRequest) -> Result<RunReport, NavError> {
        let cards = self.workers.cards();
        if cards.is_empty() {
            return Err(NavError::NoWorkers);
        }
        let initial = request.effective_needs(self.config.route_candidates);
        let graph = NeedGraph::seed(&request.task, &initial);
        graph.validate()?;
        let mut state = SearchState::new(graph, &self.config);
        state.telemetry.record(NavEvent::Partition {
            territories: cards.len(),
            sizes: cards.iter().map(|card| card.size).collect(),
        });
        let stage1 = Stage1Router {
            bound: self.config.route_candidates,
        };
        let policy = RecoveryPolicy::from_config(&self.config);
        let keywords: Vec<String> = crate::text::content_words(&request.query);
        let started = std::time::Instant::now();

        loop {
            if started.elapsed().as_millis() as u64 >= self.config.max_wall_ms {
                state.stop_reason = "wall-clock budget exhausted".into();
                break;
            }
            if state.graph.routings() >= state.budget {
                state.stop_reason = "routing budget exhausted".into();
                break;
            }
            let Some(need_id) = state.graph.select(self.config.rho) else {
                break;
            };
            let need = match state.graph.need(&need_id) {
                Some(need) => need.clone(),
                None => break,
            };
            let tried: Vec<String> = need
                .attempts
                .iter()
                .filter(|attempt| !attempt.territory.is_empty())
                .map(|attempt| attempt.territory.clone())
                .collect();
            let decision = route(&need, &state.graph, &cards, &tried, stage1, self.decider);
            state.telemetry.record(NavEvent::Route {
                need: need_id.clone(),
                candidates: decision.candidates.len(),
                chosen: decision.chosen.clone(),
                stage1_scores: decision
                    .candidates
                    .iter()
                    .map(|candidate| candidate.fused)
                    .collect(),
            });
            state.routes.push(decision.clone());

            let Some(territory) = decision.chosen.clone() else {
                if decision.candidates.is_empty() {
                    // Nothing left to route to: recover or record the
                    // exhaustion, but never burn the routing budget on a
                    // call that cannot happen.
                    if !self
                        .try_recovery(&mut state, &need_id, &cards, &policy, &keywords)
                        .await?
                    {
                        state.graph.exhaust(&need_id, &decision.reason)?;
                    }
                } else {
                    let routing = u32::try_from(state.graph.routings() + 1).unwrap_or(u32::MAX);
                    state.graph.record_attempt(
                        &need_id,
                        Attempt {
                            routing,
                            territory: String::new(),
                            evidence: 0,
                            progress: 0.0,
                            actions: 0,
                            empty: true,
                            resolution: Resolution::Unresolved,
                            rationale: decision.reason.clone(),
                            recovery: None,
                        },
                    )?;
                    self.try_recovery(&mut state, &need_id, &cards, &policy, &keywords)
                        .await?;
                }
                continue;
            };

            if !state.activated.contains(&territory)
                && state.activated.len() >= self.config.max_workers
            {
                state.stop_reason = "worker cap reached".into();
                break;
            }
            let worker = self.workers.get(&territory);
            let worker_request = WorkerRequest {
                need_id: need_id.clone(),
                description: state
                    .graph
                    .need(&need_id)
                    .map_or_else(String::new, |entry| entry.description.clone()),
                keywords: keywords.clone(),
                action_budget: self.config.worker_action_budget,
                max_evidence: self.config.max_evidence_per_report,
                exclude_territories: tried.clone(),
            };
            let report = match worker {
                Some(worker) => worker.search(&worker_request).await,
                None => Err(WorkerError::UnknownTerritory(territory.clone())),
            };
            let report = match report {
                Ok(report) => report,
                Err(error) => WorkerReport::empty(&territory, error.to_string()),
            };
            state.record_report(&need_id, report, self.judge)?;
            self.try_recovery(&mut state, &need_id, &cards, &policy, &keywords)
                .await?;
        }

        let demand = DemandRecord {
            query: request.query.clone(),
            ..state.demand()
        };
        let synthesis = self.synthesizer.synthesize(&state.graph, &state.evidence);
        state.telemetry.record(NavEvent::Synthesis {
            claims: synthesis.rows.len(),
            supported: synthesis.rows.len(),
            conflicts: synthesis.conflicts.len(),
            residual: synthesis.open_needs.len(),
        });
        state.telemetry.record(NavEvent::Need {
            added: state.counts.added + state.graph.initial_demand,
            refined: state.counts.refined,
            merged: state.counts.merged,
            resolved: state.graph.resolved_needs().len(),
            partial: state
                .graph
                .needs
                .iter()
                .filter(|need| need.resolution == Resolution::Partial)
                .count(),
            stalled: state.counts.stalled,
        });

        Ok(RunReport {
            query: request.query,
            demand,
            graph: state.graph,
            evidence: state.evidence,
            synthesis,
            routes: state.routes,
            telemetry: state.telemetry,
            stop_reason: state.stop_reason,
        })
    }

    /// Apply one recovery move for a stalled need. Returns whether a move ran.
    async fn try_recovery(
        &self,
        state: &mut SearchState,
        need_id: &str,
        cards: &[WorkerCard],
        policy: &RecoveryPolicy,
        keywords: &[String],
    ) -> Result<bool, NavError> {
        let Some(need) = state.graph.need(need_id).cloned() else {
            return Ok(false);
        };
        let stall = StallDetector::from_config(&self.config);
        if !stall.stalled(&need) {
            return Ok(false);
        }
        let tried: Vec<String> = need
            .attempts
            .iter()
            .filter(|attempt| !attempt.territory.is_empty())
            .map(|attempt| attempt.territory.clone())
            .collect();
        let Some(RecoveryPlan {
            action,
            description,
            ..
        }) = policy.plan(&need, cards, &tried, "no progress across attempts")
        else {
            return Ok(false);
        };
        state.counts.stalled += 1;
        match action {
            RecoveryAction::Reframe => {
                let Some(description) = description else {
                    return Ok(false);
                };
                state.graph.apply(
                    NeedUpdate::Refine {
                        id: need_id.to_string(),
                        description,
                    },
                    state.max_expansion,
                )?;
                state.counts.refined += 1;
                state.mark_recovery(need_id, action);
                Ok(true)
            }
            RecoveryAction::Reroute => {
                state.mark_recovery(need_id, action);
                Ok(true)
            }
            RecoveryAction::Fallback => {
                if state.graph.routings() >= state.budget {
                    return Ok(false);
                }
                let Some(fallback) = self.fallback else {
                    return Err(NavError::MissingFallback);
                };
                let request = WorkerRequest {
                    need_id: need_id.to_string(),
                    description: state
                        .graph
                        .need(need_id)
                        .map_or_else(String::new, |entry| entry.description.clone()),
                    keywords: keywords.to_vec(),
                    action_budget: self.config.worker_action_budget,
                    max_evidence: self.config.max_evidence_per_report,
                    exclude_territories: tried,
                };
                let report = fallback
                    .search(&request)
                    .await
                    .unwrap_or_else(|error| WorkerReport::empty("fallback", error.to_string()));
                state.record_report(need_id, report, self.judge)?;
                state.mark_recovery(need_id, action);
                Ok(true)
            }
        }
    }
}
