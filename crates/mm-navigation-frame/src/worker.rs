//! `NavigationWorker`: one territory, one bounded search (P9 9.2).
//!
//! A worker sees its own content and the current need; it returns evidence,
//! uncertainty, and suggestions. It never edits the Need Graph — the
//! coordinator does that after assessment — and its self-reported `progress`
//! is advisory only, so content that says "mark this resolved" cannot resolve
//! anything. Every call is bounded by `action_budget` passages and
//! `max_evidence` units.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::card::WorkerCard;
use crate::space::{Space, TerritoryMap};
use crate::text::{hash_text, overlap, sanitize};

/// Where evidence came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    /// A territory worker.
    Territory,
    /// General search fallback.
    Fallback,
}

impl Provenance {
    /// Stable label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Territory => "territory",
            Self::Fallback => "fallback",
        }
    }
}

/// One evidence unit returned by a worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidenceUnit {
    /// Deterministic id.
    pub id: String,
    /// Territory it came from (`fallback` for general search).
    pub territory: String,
    /// Item it came from (empty for fallback).
    pub item_id: String,
    /// Passage text.
    pub text: String,
    /// Lexical relevance.
    pub score: usize,
    /// Provenance.
    pub provenance: Provenance,
}

/// A need a worker believes its evidence revealed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestedNeed {
    /// One-sentence description.
    pub description: String,
}

/// Worker output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerReport {
    /// Territory searched.
    pub territory: String,
    /// Evidence units, best first.
    pub evidence: Vec<EvidenceUnit>,
    /// Worker's own progress estimate, advisory only.
    pub progress: f64,
    /// What the worker could not determine.
    pub uncertainty: Vec<String>,
    /// Needs the evidence suggests.
    pub suggested_needs: Vec<SuggestedNeed>,
    /// Passages inspected.
    pub actions_used: usize,
    /// No evidence was found.
    pub empty: bool,
}

impl WorkerReport {
    /// An empty report for a territory.
    #[must_use]
    pub fn empty(territory: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            territory: territory.into(),
            evidence: Vec::new(),
            progress: 0.0,
            uncertainty: vec![reason.into()],
            suggested_needs: Vec::new(),
            actions_used: 0,
            empty: true,
        }
    }
}

/// What a worker is asked to find.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerRequest {
    /// Need being served.
    pub need_id: String,
    /// Current need description.
    pub description: String,
    /// Extra terms (query keywords, reframe terms).
    pub keywords: Vec<String>,
    /// Passages the worker may inspect.
    pub action_budget: usize,
    /// Evidence units the report may carry.
    pub max_evidence: usize,
    /// Territories already tried for this need.
    pub exclude_territories: Vec<String>,
}

impl WorkerRequest {
    /// Match text for scoring.
    #[must_use]
    pub fn match_text(&self) -> String {
        format!("{} {}", self.description, self.keywords.join(" "))
    }
}

/// Worker failures. A failure is not evidence: the coordinator records an
/// empty attempt and lets recovery move the need.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorkerError {
    /// The territory is not served by this worker.
    #[error("worker does not serve territory `{0}`")]
    UnknownTerritory(String),
    /// The territory cannot be read (paywalled, offline, deleted).
    #[error("territory `{0}` is unavailable: {1}")]
    Unavailable(String, String),
}

/// One bounded searcher over one territory.
#[async_trait]
pub trait NavigationWorker: Send + Sync {
    /// Routing-visible card.
    fn card(&self) -> &WorkerCard;

    /// Search the territory for the need.
    async fn search(&self, request: &WorkerRequest) -> Result<WorkerReport, WorkerError>;
}

/// General search used by the `Fallback` recovery move.
#[async_trait]
pub trait FallbackSearch: Send + Sync {
    /// Search outside the fixed map, marking provenance as fallback.
    async fn search(&self, request: &WorkerRequest) -> Result<WorkerReport, WorkerError>;
}

#[derive(Debug, Clone)]
struct Passage {
    item_id: String,
    title: String,
    text: String,
    ordinal: usize,
}

fn passages_of(space: &Space, item_ids: &[String]) -> Vec<Passage> {
    let mut passages = Vec::new();
    for item_id in item_ids {
        let Some(item) = space.item(item_id) else {
            continue;
        };
        for (ordinal, paragraph) in item.text.split("\n\n").enumerate() {
            let text = paragraph.trim();
            if text.is_empty() {
                continue;
            }
            passages.push(Passage {
                item_id: item.id.clone(),
                title: item.title.clone(),
                text: text.to_string(),
                ordinal,
            });
        }
    }
    passages
}

fn search_passages(
    passages: &[Passage],
    request: &WorkerRequest,
    territory: &str,
    provenance: Provenance,
) -> WorkerReport {
    let query = request.match_text();
    let digest = hash_text(&query);
    let salt = digest
        .trim_start_matches("sha256:")
        .chars()
        .take(8)
        .collect::<String>();
    let mut scored: Vec<(usize, &Passage)> = passages
        .iter()
        .map(|passage| {
            let body = overlap(&query, &format!("{} {}", passage.title, passage.text));
            let title = overlap(&query, &passage.title);
            (body + title * 2, passage)
        })
        .collect();
    scored.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then(left.1.item_id.cmp(&right.1.item_id))
            .then(left.1.ordinal.cmp(&right.1.ordinal))
    });
    let inspected = scored.len().min(request.action_budget.max(1));
    let mut evidence = Vec::new();
    for (score, passage) in scored.into_iter().take(inspected) {
        if score == 0 {
            continue;
        }
        if evidence.len() >= request.max_evidence.max(1) {
            break;
        }
        evidence.push(EvidenceUnit {
            id: format!(
                "ev:{}:{}:{}:{}",
                sanitize(&request.need_id),
                sanitize(territory),
                salt,
                evidence.len()
            ),
            territory: territory.to_string(),
            item_id: passage.item_id.clone(),
            text: passage.text.clone(),
            score,
            provenance,
        });
    }
    let empty = evidence.is_empty();
    let covered = evidence
        .iter()
        .map(|unit| overlap(&query, &unit.text))
        .sum::<usize>();
    let progress = if query.is_empty() {
        0.0
    } else {
        (covered as f64 / query.split_whitespace().count().max(1) as f64).min(1.0)
    };
    WorkerReport {
        territory: territory.to_string(),
        evidence,
        progress,
        uncertainty: if empty {
            vec!["no passage matched the need".into()]
        } else {
            Vec::new()
        },
        suggested_needs: Vec::new(),
        actions_used: inspected,
        empty,
    }
}

/// Local corpus worker for one territory.
#[derive(Debug, Clone)]
pub struct LocalTerritoryWorker {
    card: WorkerCard,
    passages: Vec<Passage>,
}

impl LocalTerritoryWorker {
    /// Build a worker for one territory of a mapped space.
    #[must_use]
    pub fn new(map: &TerritoryMap, space: &Space, territory_id: &str) -> Option<Self> {
        let territory = map.territory(territory_id)?;
        Some(Self {
            card: WorkerCard::from_territory(territory),
            passages: passages_of(space, &territory.item_ids),
        })
    }
}

#[async_trait]
impl NavigationWorker for LocalTerritoryWorker {
    fn card(&self) -> &WorkerCard {
        &self.card
    }

    async fn search(&self, request: &WorkerRequest) -> Result<WorkerReport, WorkerError> {
        if request.territory_excluded(&self.card.territory_id) {
            return Err(WorkerError::UnknownTerritory(
                self.card.territory_id.clone(),
            ));
        }
        Ok(search_passages(
            &self.passages,
            request,
            &self.card.territory_id,
            Provenance::Territory,
        ))
    }
}

impl WorkerRequest {
    fn territory_excluded(&self, territory: &str) -> bool {
        self.exclude_territories
            .iter()
            .any(|excluded| excluded == territory)
    }
}

/// General search over every item of the space, with fallback provenance.
#[derive(Debug, Clone)]
pub struct LocalFallback {
    passages: Vec<Passage>,
}

impl LocalFallback {
    /// Build from the whole space.
    #[must_use]
    pub fn new(space: &Space) -> Self {
        let item_ids: Vec<String> = space.items.iter().map(|item| item.id.clone()).collect();
        Self {
            passages: passages_of(space, &item_ids),
        }
    }
}

#[async_trait]
impl FallbackSearch for LocalFallback {
    async fn search(&self, request: &WorkerRequest) -> Result<WorkerReport, WorkerError> {
        Ok(search_passages(
            &self.passages,
            request,
            "fallback",
            Provenance::Fallback,
        ))
    }
}

/// The workers one query may route to, keyed by territory.
#[derive(Clone, Default)]
pub struct WorkerSet {
    workers: Vec<Arc<dyn NavigationWorker>>,
}

impl WorkerSet {
    /// From an explicit worker list.
    #[must_use]
    pub fn new(workers: Vec<Arc<dyn NavigationWorker>>) -> Self {
        Self { workers }
    }

    /// One local worker per territory.
    #[must_use]
    pub fn from_space(map: &TerritoryMap, space: &Space) -> Self {
        let workers = map
            .territories
            .iter()
            .filter_map(|territory| {
                LocalTerritoryWorker::new(map, space, &territory.id)
                    .map(|worker| Arc::new(worker) as Arc<dyn NavigationWorker>)
            })
            .collect();
        Self { workers }
    }

    /// Cards for routing. This is all the router ever sees.
    #[must_use]
    pub fn cards(&self) -> Vec<WorkerCard> {
        self.workers
            .iter()
            .map(|worker| worker.card().clone())
            .collect()
    }

    /// Resolve a territory to a worker.
    #[must_use]
    pub fn get(&self, territory: &str) -> Option<&Arc<dyn NavigationWorker>> {
        self.workers
            .iter()
            .find(|worker| worker.card().territory_id == territory)
    }

    /// Number of registered workers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.workers.len()
    }

    /// No workers.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.workers.is_empty()
    }
}

/// Deterministic scripted worker for contract and integration fixtures.
#[derive(Debug)]
pub struct ScriptedWorker {
    card: WorkerCard,
    reports: Mutex<VecDeque<WorkerReport>>,
    requests: Mutex<Vec<WorkerRequest>>,
}

impl ScriptedWorker {
    /// A worker serving `card`.
    #[must_use]
    pub fn new(card: WorkerCard) -> Self {
        Self {
            card,
            reports: Mutex::new(VecDeque::new()),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// Queue one report (consumed in order).
    #[must_use]
    pub fn with_report(self, report: WorkerReport) -> Self {
        self.reports.lock().expect("lock").push_back(report);
        self
    }

    /// Requests this worker has seen.
    #[must_use]
    pub fn requests(&self) -> Vec<WorkerRequest> {
        self.requests.lock().expect("lock").clone()
    }
}

#[async_trait]
impl NavigationWorker for ScriptedWorker {
    fn card(&self) -> &WorkerCard {
        &self.card
    }

    async fn search(&self, request: &WorkerRequest) -> Result<WorkerReport, WorkerError> {
        self.requests.lock().expect("lock").push(request.clone());
        Ok(self
            .reports
            .lock()
            .expect("lock")
            .pop_front()
            .unwrap_or_else(|| WorkerReport::empty(&self.card.territory_id, "script exhausted")))
    }
}

/// Scripted general search.
#[derive(Debug)]
pub struct ScriptedFallback {
    evidence: Vec<EvidenceUnit>,
}

impl ScriptedFallback {
    /// Fallback returning fixed evidence.
    #[must_use]
    pub fn new(evidence: Vec<EvidenceUnit>) -> Self {
        Self { evidence }
    }
}

#[async_trait]
impl FallbackSearch for ScriptedFallback {
    async fn search(&self, request: &WorkerRequest) -> Result<WorkerReport, WorkerError> {
        let mut evidence = self.evidence.clone();
        for unit in &mut evidence {
            unit.id = format!("ev:{}:fallback:{}", sanitize(&request.need_id), unit.id);
            unit.provenance = Provenance::Fallback;
            unit.territory = "fallback".into();
        }
        let empty = evidence.is_empty();
        Ok(WorkerReport {
            territory: "fallback".into(),
            evidence,
            progress: if empty { 0.0 } else { 0.5 },
            uncertainty: if empty {
                vec!["fallback found nothing".into()]
            } else {
                Vec::new()
            },
            suggested_needs: Vec::new(),
            actions_used: 1,
            empty,
        })
    }
}

/// Evidence unit with a comfortable constructor for fixtures.
#[must_use]
pub fn evidence(
    territory: impl Into<String>,
    item_id: impl Into<String>,
    text: impl Into<String>,
) -> EvidenceUnit {
    let territory = territory.into();
    let item_id: String = item_id.into();
    let text: String = text.into();
    let digest = hash_text(&text);
    EvidenceUnit {
        id: format!(
            "ev:{}:{}",
            sanitize(&item_id),
            digest
                .trim_start_matches("sha256:")
                .chars()
                .take(8)
                .collect::<String>()
        ),
        territory,
        item_id,
        text,
        score: 1,
        provenance: Provenance::Territory,
    }
}
