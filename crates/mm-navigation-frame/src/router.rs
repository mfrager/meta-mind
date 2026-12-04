//! Two-stage routing over `WorkerCard`s (P9 9.4).
//!
//! Stage 1 is deterministic and non-LLM: a sparse lexical score, a dense
//! signal, and reciprocal-rank fusion, bounded to `nav.route_candidates`.
//! Stage 2 is a delegated decision that sees only the need, `G_t`, and those
//! candidates — a model call in production, a deterministic stand-in here.
//! Candidate lists are logged so a bad route is auditable after the fact.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::card::WorkerCard;
use crate::need::{InformationNeed, NeedGraph};
use crate::text::{content_words, trigram_cosine};

const RRF_K: f64 = 60.0;

/// One scored territory handed to stage 2.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    /// Territory.
    pub territory: String,
    /// BM25-style lexical score.
    pub sparse: f64,
    /// Trigram cosine (the dense-slot signal).
    pub dense: f64,
    /// Reciprocal-rank fusion of the two.
    pub fused: f64,
}

/// The whole routing decision, candidates included.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteDecision {
    /// Need routed.
    pub need: String,
    /// Bounded candidate list.
    pub candidates: Vec<Candidate>,
    /// Chosen territory, if any.
    pub chosen: Option<String>,
    /// Stage-2 reason.
    pub reason: String,
    /// Territories skipped because the need already tried them.
    pub excluded: Vec<String>,
}

/// Stage 2's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteChoice {
    /// Territory chosen.
    pub chosen: Option<String>,
    /// Why.
    pub reason: String,
}

/// Delegated stage-2 decision (need + `G_t` + candidates only).
pub trait RouteDecider: Send + Sync {
    /// Choose at most one candidate.
    fn decide(
        &self,
        need: &InformationNeed,
        graph: &NeedGraph,
        candidates: &[Candidate],
    ) -> RouteChoice;
}

/// Deterministic stand-in for the stage-2 model call.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeuristicDecider {
    /// Minimum fused score worth a worker call.
    pub min_fused: f64,
}

impl Default for HeuristicDecider {
    fn default() -> Self {
        Self {
            min_fused: 1.0 / (RRF_K + 1.0),
        }
    }
}

impl RouteDecider for HeuristicDecider {
    fn decide(
        &self,
        _need: &InformationNeed,
        _graph: &NeedGraph,
        candidates: &[Candidate],
    ) -> RouteChoice {
        match candidates.first() {
            Some(candidate) if candidate.fused >= self.min_fused => RouteChoice {
                chosen: Some(candidate.territory.clone()),
                reason: format!(
                    "top fused candidate (sparse={:.3}, dense={:.3})",
                    candidate.sparse, candidate.dense
                ),
            },
            _ => RouteChoice {
                chosen: None,
                reason: "no candidate above the fusion floor".into(),
            },
        }
    }
}

/// Fixture decider: pick a named territory when it is among the candidates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptedDecider {
    /// Need id → territory.
    pub picks: BTreeMap<String, String>,
    /// Fall back to the heuristic when a need has no scripted pick.
    pub fallback_to_top: bool,
}

impl ScriptedDecider {
    /// A decider that only picks its scripted territories.
    #[must_use]
    pub fn new(picks: BTreeMap<String, String>) -> Self {
        Self {
            picks,
            fallback_to_top: false,
        }
    }

    /// Keep the heuristic for needs without a scripted pick.
    #[must_use]
    pub fn with_heuristic(mut self) -> Self {
        self.fallback_to_top = true;
        self
    }
}

impl RouteDecider for ScriptedDecider {
    fn decide(
        &self,
        need: &InformationNeed,
        graph: &NeedGraph,
        candidates: &[Candidate],
    ) -> RouteChoice {
        if let Some(wanted) = self.picks.get(&need.id) {
            if candidates
                .iter()
                .any(|candidate| &candidate.territory == wanted)
            {
                return RouteChoice {
                    chosen: Some(wanted.clone()),
                    reason: "scripted pick".into(),
                };
            }
            return RouteChoice {
                chosen: None,
                reason: format!("scripted territory `{wanted}` is outside the candidate bound"),
            };
        }
        if self.fallback_to_top {
            return HeuristicDecider::default().decide(need, graph, candidates);
        }
        RouteChoice {
            chosen: None,
            reason: "no scripted pick".into(),
        }
    }
}

/// Stage 1: rank cards for one need, bounded to `bound` candidates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage1Router {
    /// `nav.route_candidates`.
    pub bound: usize,
}

impl Stage1Router {
    /// Rank and bound.
    #[must_use]
    pub fn rank(
        &self,
        need: &InformationNeed,
        cards: &[WorkerCard],
        exclude: &[String],
    ) -> Vec<Candidate> {
        let excluded: BTreeSet<&str> = exclude.iter().map(String::as_str).collect();
        let docs: Vec<(&WorkerCard, Vec<String>)> = cards
            .iter()
            .filter(|card| !excluded.contains(card.territory_id.as_str()))
            .map(|card| (card, content_words(&card.search_text())))
            .collect();
        if docs.is_empty() {
            return Vec::new();
        }
        let query = content_words(&need.description);
        let mut document_frequency: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, terms) in &docs {
            let unique: BTreeSet<&str> = terms.iter().map(String::as_str).collect();
            for term in unique {
                *document_frequency.entry(term).or_default() += 1;
            }
        }
        let total = docs.len() as f64;
        let average_length =
            docs.iter().map(|(_, terms)| terms.len()).sum::<usize>() as f64 / total;
        let scored: Vec<(usize, f64, f64)> = docs
            .iter()
            .enumerate()
            .map(|(index, (card, terms))| {
                let mut sparse = 0.0;
                for term in &query {
                    let frequency = terms.iter().filter(|candidate| *candidate == term).count();
                    if frequency == 0 {
                        continue;
                    }
                    let df = *document_frequency.get(term.as_str()).unwrap_or(&0) as f64;
                    let idf = (1.0 + (total - df + 0.5) / (df + 0.5)).ln();
                    let length = terms.len().max(1) as f64;
                    let tf = frequency as f64;
                    sparse += idf * (tf * 2.2)
                        / (tf + 1.2 * (1.0 - 0.75 + 0.75 * length / average_length.max(1.0)));
                }
                let dense = trigram_cosine(&need.description, &card.search_text());
                (index, sparse, dense)
            })
            .collect();

        let mut sparse_order: Vec<usize> = (0..scored.len()).collect();
        sparse_order.sort_by(|left, right| {
            scored[*right]
                .1
                .partial_cmp(&scored[*left].1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(scored[*left].0.cmp(&scored[*right].0))
        });
        let mut dense_order: Vec<usize> = (0..scored.len()).collect();
        dense_order.sort_by(|left, right| {
            scored[*right]
                .2
                .partial_cmp(&scored[*left].2)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(scored[*left].0.cmp(&scored[*right].0))
        });
        let mut fused: Vec<f64> = vec![1.0 / (RRF_K + 1.0); scored.len()];
        for (rank, index) in sparse_order.iter().enumerate() {
            fused[*index] += 1.0 / (RRF_K + rank as f64 + 1.0);
        }
        for (rank, index) in dense_order.iter().enumerate() {
            fused[*index] += 1.0 / (RRF_K + rank as f64 + 1.0);
        }
        let mut candidates: Vec<Candidate> = scored
            .iter()
            .map(|(index, sparse, dense)| Candidate {
                territory: docs[*index].0.territory_id.clone(),
                sparse: *sparse,
                dense: *dense,
                fused: fused[*index],
            })
            .collect();
        // A lexical hit outranks a trigram-only match: the dense signal is a
        // recall aid, not a reason to spend a worker call on a territory that
        // shares no term with the need.
        candidates.sort_by(|left, right| {
            let left_zero = left.sparse <= 0.0;
            let right_zero = right.sparse <= 0.0;
            left_zero
                .cmp(&right_zero)
                .then(
                    right
                        .fused
                        .partial_cmp(&left.fused)
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
                .then(
                    right
                        .sparse
                        .partial_cmp(&left.sparse)
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
                .then(left.territory.cmp(&right.territory))
        });
        candidates.truncate(self.bound.max(1));
        candidates
    }
}

/// Route one need: stage 1 ranking, then the stage-2 decision.
#[must_use]
pub fn route(
    need: &InformationNeed,
    graph: &NeedGraph,
    cards: &[WorkerCard],
    exclude: &[String],
    stage1: Stage1Router,
    decider: &dyn RouteDecider,
) -> RouteDecision {
    let candidates = stage1.rank(need, cards, exclude);
    let choice = decider.decide(need, graph, &candidates);
    let in_bound = choice
        .chosen
        .as_ref()
        .is_some_and(|territory| candidates.iter().any(|card| &card.territory == territory));
    let reason = if in_bound || choice.chosen.is_none() {
        choice.reason
    } else {
        format!("{} (outside candidate bound, ignored)", choice.reason)
    };
    RouteDecision {
        need: need.id.clone(),
        candidates,
        chosen: if in_bound { choice.chosen } else { None },
        reason,
        excluded: exclude.to_vec(),
    }
}
