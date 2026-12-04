//! The Need Graph (P9 9.3): a revisable record of what the query still needs.
//!
//! `G_t` holds one record per information need with its three-valued
//! resolution, evidence, attempts, progress, and dependencies. Only the
//! coordinator writes it, and every write goes through [`NeedGraph::apply`],
//! which enforces the update rules: a need cannot be resolved without
//! evidence (NC8), an unresolved need cannot be pruned, dependency cycles are
//! rejected, and evidence-revealed expansion is capped. Recovery moves a need,
//! it never rebuilds the map.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::recovery::RecoveryAction;
use crate::text::{content_set, normalize};

/// Three-valued resolution of a need (P9 9.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    /// No progress.
    Unresolved,
    /// Progress, with gaps.
    Partial,
    /// Satisfied by evidence, without contradiction.
    Resolved,
}

impl Resolution {
    /// Stable label used in telemetry and goldens.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unresolved => "unresolved",
            Self::Partial => "partial",
            Self::Resolved => "resolved",
        }
    }

    /// Controlled-term IRI (§13.5).
    #[must_use]
    pub fn term_iri(self) -> &'static str {
        match self {
            Self::Unresolved => "urn:mm:prim:resolutionUnresolved",
            Self::Partial => "urn:mm:prim:resolutionPartial",
            Self::Resolved => "urn:mm:prim:resolutionResolved",
        }
    }

    /// Parse the controlled-term IRI back.
    #[must_use]
    pub fn from_term_iri(iri: &str) -> Option<Self> {
        match iri {
            "urn:mm:prim:resolutionUnresolved" => Some(Self::Unresolved),
            "urn:mm:prim:resolutionPartial" => Some(Self::Partial),
            "urn:mm:prim:resolutionResolved" => Some(Self::Resolved),
            _ => None,
        }
    }
}

/// Where a need came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedOrigin {
    /// Decomposed from the query; counts toward `D(q)`.
    Query,
    /// Revealed by evidence during a search.
    Evidence,
    /// A narrowed restatement of another need.
    Refinement,
    /// A stall recovery restatement.
    Reframe,
}

impl NeedOrigin {
    /// Stable label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Evidence => "evidence",
            Self::Refinement => "refinement",
            Self::Reframe => "reframe",
        }
    }
}

/// One worker call recorded for a need.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    /// Global routing ordinal (1-based, `K(q)` so far).
    pub routing: u32,
    /// Territory the worker searched (empty when none was chosen).
    pub territory: String,
    /// Evidence units the worker reported.
    pub evidence: usize,
    /// Assessed coverage after the call (0.0–1.0).
    pub progress: f64,
    /// Passages the worker inspected (0 when no worker was called).
    pub actions: usize,
    /// The report carried no evidence.
    pub empty: bool,
    /// Assessment after the call.
    pub resolution: Resolution,
    /// Assessment rationale.
    pub rationale: String,
    /// Recovery applied after this attempt, if any.
    pub recovery: Option<RecoveryAction>,
}

/// One information need.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InformationNeed {
    /// Stable id (`need:3`).
    pub id: String,
    /// Order in the graph (S12: dense, 0..n-1).
    pub sequence: u32,
    /// What must be found, in one sentence.
    pub description: String,
    /// Current three-valued status.
    pub resolution: Resolution,
    /// Evidence ids attached to this need, in arrival order.
    pub evidence: Vec<String>,
    /// Every worker call for this need, in order.
    pub attempts: Vec<Attempt>,
    /// Best content coverage seen, 0.0–1.0.
    pub progress: f64,
    /// Needs that must resolve first.
    pub dependencies: Vec<String>,
    /// Where the need came from.
    pub origin: NeedOrigin,
    /// Parent need for refinements and evidence-revealed needs.
    pub parent: Option<String>,
    /// True when the answer cannot be complete without this need.
    pub required: bool,
    /// True when recovery or refinement narrowed the description.
    pub narrowed: bool,
    /// Ids merged into this need.
    pub merged_from: Vec<String>,
    /// No routable territory remains; kept open, never dropped.
    pub exhausted: bool,
    /// Why it was exhausted.
    pub exhaustion: Option<String>,
}

impl InformationNeed {
    /// Number of routings spent on this need.
    #[must_use]
    pub fn routings(&self) -> usize {
        self.attempts.len()
    }

    /// Is the need still open?
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.resolution != Resolution::Resolved
    }
}

/// One recorded change, kept for snapshots and the graph record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum NeedChange {
    /// A need was satisfied.
    Resolved {
        /// Need id.
        need: String,
        /// Evidence count.
        evidence: usize,
    },
    /// A need made progress but has gaps.
    Partial {
        /// Need id.
        need: String,
        /// Coverage.
        progress: f64,
    },
    /// A need description was narrowed.
    Refined {
        /// Need id.
        need: String,
    },
    /// Evidence revealed a new need.
    Added {
        /// New need id.
        need: String,
        /// Parent need.
        parent: String,
    },
    /// A dependency was added.
    Dependency {
        /// Dependent need.
        need: String,
        /// Prerequisite need.
        on: String,
    },
    /// Two duplicate needs were merged.
    Merged {
        /// Absorbed need.
        from: String,
        /// Surviving need.
        into: String,
    },
    /// A resolved or duplicate need was removed.
    Pruned {
        /// Removed need.
        need: String,
    },
    /// A suggested need already existed; nothing was added.
    Duplicate {
        /// Existing need.
        need: String,
    },
    /// No routable territory remains for a need; it stays open.
    Exhausted {
        /// Need id.
        need: String,
        /// Why.
        reason: String,
    },
}

/// A graph update, the only way to change a need.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "update", rename_all = "snake_case")]
pub enum NeedUpdate {
    /// Satisfy a need with evidence.
    Resolve {
        /// Need id.
        id: String,
        /// Evidence ids (non-empty).
        evidence: Vec<String>,
    },
    /// Record progress with gaps.
    Partial {
        /// Need id.
        id: String,
        /// Evidence ids (non-empty).
        evidence: Vec<String>,
        /// Coverage, 0.0–1.0.
        progress: f64,
        /// Optional narrower description.
        narrowed: Option<String>,
    },
    /// Narrow a description without changing status.
    Refine {
        /// Need id.
        id: String,
        /// New description.
        description: String,
    },
    /// Add a need revealed by evidence.
    AddRevealed {
        /// Parent need.
        parent: String,
        /// New description.
        description: String,
        /// Whether the answer is incomplete without it.
        required: bool,
    },
    /// Declare a dependency.
    AddDependency {
        /// Dependent need.
        id: String,
        /// Prerequisite need.
        on: String,
    },
    /// Merge a duplicate need into another.
    Merge {
        /// Absorbed need.
        from: String,
        /// Surviving need.
        into: String,
    },
    /// Remove a need that is resolved or a merged duplicate.
    Prune {
        /// Need id.
        id: String,
    },
}

/// Graph update failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NeedError {
    /// Unknown need id.
    #[error("unknown need `{0}`")]
    UnknownNeed(String),
    /// Duplicate need id.
    #[error("duplicate need `{0}`")]
    DuplicateNeed(String),
    /// A dependency cycle would exist.
    #[error("dependency cycle through `{0}`")]
    Cycle(String),
    /// Resolve without evidence (NC8).
    #[error("need `{0}` cannot be resolved without evidence")]
    MissingEvidence(String),
    /// Already resolved.
    #[error("need `{0}` is already resolved")]
    AlreadyResolved(String),
    /// Pruning an unresolved need would silently drop it.
    #[error("need `{0}` is unresolved and cannot be pruned")]
    UnresolvedPrune(String),
    /// Expansion cap reached.
    #[error("need `{0}` reached the expansion cap")]
    ExpansionExceeded(String),
    /// Merge of unrelated needs.
    #[error("needs `{0}` and `{1}` are not duplicates")]
    NotDuplicate(String, String),
    /// Empty description.
    #[error("need description is empty")]
    EmptyDescription,
    /// Self-dependency.
    #[error("need `{0}` cannot depend on itself")]
    SelfDependency(String),
}

/// Initial need handed to the coordinator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitialNeed {
    /// What must be found.
    pub description: String,
    /// Indices of prerequisite initial needs.
    pub dependencies: Vec<usize>,
    /// Required for a complete answer.
    pub required: bool,
}

impl InitialNeed {
    /// A required need with no dependencies.
    #[must_use]
    pub fn new(description: impl Into<String>) -> Self {
        Self {
            description: description.into(),
            dependencies: Vec::new(),
            required: true,
        }
    }

    /// A need that may remain open.
    #[must_use]
    pub fn optional(description: impl Into<String>) -> Self {
        Self {
            description: description.into(),
            dependencies: Vec::new(),
            required: false,
        }
    }

    /// Declare prerequisites by index.
    #[must_use]
    pub fn depends_on(mut self, indices: &[usize]) -> Self {
        self.dependencies = indices.to_vec();
        self
    }
}

/// The revisable need graph `G_t`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeedGraph {
    /// Owning task.
    pub task: String,
    /// Revision, incremented on every accepted update.
    pub revision: u32,
    /// `D(q)`: needs decomposed from the query.
    pub initial_demand: usize,
    /// Needs in creation order.
    pub needs: Vec<InformationNeed>,
    /// Accepted changes, in order.
    pub changes: Vec<NeedChange>,
}

impl NeedGraph {
    /// Empty graph for a task.
    #[must_use]
    pub fn new(task: impl Into<String>) -> Self {
        Self {
            task: task.into(),
            revision: 0,
            initial_demand: 0,
            needs: Vec::new(),
            changes: Vec::new(),
        }
    }

    /// Seed a graph from decomposed needs.
    #[must_use]
    pub fn seed(task: impl Into<String>, initial: &[InitialNeed]) -> Self {
        let mut graph = Self::new(task);
        let mut ids = Vec::new();
        for need in initial {
            let id = graph.push_need(&need.description, NeedOrigin::Query, need.required, None);
            ids.push(id);
        }
        for (ordinal, need) in initial.iter().enumerate() {
            for dependency in &need.dependencies {
                if let (Some(on), Some(id)) = (ids.get(*dependency), ids.get(ordinal)) {
                    if let Some(entry) = graph.need_mut(id) {
                        entry.dependencies.push(on.clone());
                    }
                }
            }
        }
        graph.initial_demand = ids.len();
        graph
    }

    fn push_need(
        &mut self,
        description: &str,
        origin: NeedOrigin,
        required: bool,
        parent: Option<String>,
    ) -> String {
        let id = format!("need:{}", self.needs.len() + 1);
        let sequence = u32::try_from(self.needs.len()).unwrap_or(u32::MAX);
        self.needs.push(InformationNeed {
            id: id.clone(),
            sequence,
            description: description.trim().to_string(),
            resolution: Resolution::Unresolved,
            evidence: Vec::new(),
            attempts: Vec::new(),
            progress: 0.0,
            dependencies: Vec::new(),
            origin,
            parent,
            required,
            narrowed: false,
            merged_from: Vec::new(),
            exhausted: false,
            exhaustion: None,
        });
        id
    }

    /// Number of needs (S12 sequence bound).
    #[must_use]
    pub fn len(&self) -> usize {
        self.needs.len()
    }

    /// No needs.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.needs.is_empty()
    }

    /// Look up a need.
    #[must_use]
    pub fn need(&self, id: &str) -> Option<&InformationNeed> {
        self.needs.iter().find(|need| need.id == id)
    }

    /// Mutable lookup (only `apply` and `record_attempt` should use it).
    pub fn need_mut(&mut self, id: &str) -> Option<&mut InformationNeed> {
        self.needs.iter_mut().find(|need| need.id == id)
    }

    /// Total routings spent.
    #[must_use]
    pub fn routings(&self) -> usize {
        self.needs.iter().map(InformationNeed::routings).sum()
    }

    /// Needs that are not resolved, in order (Q11's answer).
    #[must_use]
    pub fn open_needs(&self) -> Vec<&InformationNeed> {
        self.needs.iter().filter(|need| need.is_open()).collect()
    }

    /// Resolved needs, in order.
    #[must_use]
    pub fn resolved_needs(&self) -> Vec<&InformationNeed> {
        self.needs
            .iter()
            .filter(|need| need.resolution == Resolution::Resolved)
            .collect()
    }

    /// Needs whose dependencies are all resolved, still open, and not yet
    /// exhausted at `rho` routings. Highest value first.
    #[must_use]
    pub fn select(&self, rho: usize) -> Option<String> {
        let resolved: BTreeSet<&str> = self
            .needs
            .iter()
            .filter(|need| need.resolution == Resolution::Resolved)
            .map(|need| need.id.as_str())
            .collect();
        let mut best: Option<(&InformationNeed, f64)> = None;
        for need in &self.needs {
            if !need.is_open() || need.exhausted || need.routings() >= rho.max(1) {
                continue;
            }
            if !need
                .dependencies
                .iter()
                .all(|dependency| resolved.contains(dependency.as_str()))
            {
                continue;
            }
            let value = if need.required { 2.0 } else { 1.0 }
                + (1.0 - need.progress)
                + 1.0 / (1.0 + need.routings() as f64);
            best = match best {
                Some((current, current_value))
                    if current_value > value
                        || (current_value == value && current.sequence < need.sequence) =>
                {
                    Some((current, current_value))
                }
                _ => Some((need, value)),
            };
        }
        best.map(|(need, _)| need.id.clone())
    }

    /// Mark a need unroutable without removing it (never silently dropped).
    pub fn exhaust(&mut self, id: &str, reason: &str) -> Result<NeedChange, NeedError> {
        let need = self
            .need_mut(id)
            .ok_or_else(|| NeedError::UnknownNeed(id.to_string()))?;
        need.exhausted = true;
        need.exhaustion = Some(reason.to_string());
        let change = NeedChange::Exhausted {
            need: id.to_string(),
            reason: reason.to_string(),
        };
        self.changes.push(change.clone());
        self.revision += 1;
        Ok(change)
    }

    /// Record one worker call for a need.
    pub fn record_attempt(&mut self, id: &str, attempt: Attempt) -> Result<(), NeedError> {
        let need = self
            .need_mut(id)
            .ok_or_else(|| NeedError::UnknownNeed(id.to_string()))?;
        need.attempts.push(attempt);
        self.revision += 1;
        Ok(())
    }

    /// Apply one update under the graph rules.
    pub fn apply(
        &mut self,
        update: NeedUpdate,
        max_expansion: usize,
    ) -> Result<NeedChange, NeedError> {
        match update {
            NeedUpdate::Resolve { id, evidence } => {
                if evidence.is_empty() {
                    return Err(NeedError::MissingEvidence(id));
                }
                let need = self
                    .need_mut(&id)
                    .ok_or_else(|| NeedError::UnknownNeed(id.clone()))?;
                if need.resolution == Resolution::Resolved {
                    return Err(NeedError::AlreadyResolved(id));
                }
                for unit in evidence {
                    if !need.evidence.contains(&unit) {
                        need.evidence.push(unit);
                    }
                }
                need.resolution = Resolution::Resolved;
                need.progress = 1.0;
                let change = NeedChange::Resolved {
                    need: id,
                    evidence: need.evidence.len(),
                };
                self.changes.push(change.clone());
                self.revision += 1;
                Ok(change)
            }
            NeedUpdate::Partial {
                id,
                evidence,
                progress,
                narrowed,
            } => {
                if evidence.is_empty() {
                    return Err(NeedError::MissingEvidence(id));
                }
                let need = self
                    .need_mut(&id)
                    .ok_or_else(|| NeedError::UnknownNeed(id.clone()))?;
                for unit in evidence {
                    if !need.evidence.contains(&unit) {
                        need.evidence.push(unit);
                    }
                }
                need.progress = need.progress.max(progress.clamp(0.0, 0.99));
                if need.resolution == Resolution::Unresolved {
                    need.resolution = Resolution::Partial;
                }
                if let Some(description) = narrowed {
                    if !description.trim().is_empty() {
                        need.description = description.trim().to_string();
                        need.narrowed = true;
                    }
                }
                let change = NeedChange::Partial {
                    need: id,
                    progress: need.progress,
                };
                self.changes.push(change.clone());
                self.revision += 1;
                Ok(change)
            }
            NeedUpdate::Refine { id, description } => {
                if description.trim().is_empty() {
                    return Err(NeedError::EmptyDescription);
                }
                let need = self
                    .need_mut(&id)
                    .ok_or_else(|| NeedError::UnknownNeed(id.clone()))?;
                need.description = description.trim().to_string();
                need.narrowed = true;
                let change = NeedChange::Refined { need: id };
                self.changes.push(change.clone());
                self.revision += 1;
                Ok(change)
            }
            NeedUpdate::AddRevealed {
                parent,
                description,
                required,
            } => {
                if description.trim().is_empty() {
                    return Err(NeedError::EmptyDescription);
                }
                let normalized = normalize(&description);
                if self
                    .needs
                    .iter()
                    .any(|need| normalize(&need.description) == normalized)
                {
                    // A duplicate is a merge, not an addition.
                    let existing = self
                        .needs
                        .iter()
                        .find(|need| normalize(&need.description) == normalized)
                        .map(|need| need.id.clone())
                        .expect("just found");
                    return Ok(NeedChange::Duplicate { need: existing });
                }
                if self.need(&parent).is_none() {
                    return Err(NeedError::UnknownNeed(parent));
                }
                let expansion = self
                    .needs
                    .iter()
                    .filter(|need| need.parent.as_deref() == Some(parent.as_str()))
                    .count();
                if expansion >= max_expansion {
                    return Err(NeedError::ExpansionExceeded(parent));
                }
                let id = self.push_need(
                    &description,
                    NeedOrigin::Evidence,
                    required,
                    Some(parent.clone()),
                );
                let change = NeedChange::Added { need: id, parent };
                self.changes.push(change.clone());
                self.revision += 1;
                Ok(change)
            }
            NeedUpdate::AddDependency { id, on } => {
                if id == on {
                    return Err(NeedError::SelfDependency(id));
                }
                if self.need(&id).is_none() {
                    return Err(NeedError::UnknownNeed(id));
                }
                if self.need(&on).is_none() {
                    return Err(NeedError::UnknownNeed(on));
                }
                if let Some(need) = self.need_mut(&id) {
                    if !need.dependencies.contains(&on) {
                        need.dependencies.push(on.clone());
                    }
                }
                if let Err(error) = self.validate() {
                    if let Some(need) = self.need_mut(&id) {
                        need.dependencies.retain(|dependency| dependency != &on);
                    }
                    return Err(error);
                }
                let change = NeedChange::Dependency { need: id, on };
                self.changes.push(change.clone());
                self.revision += 1;
                Ok(change)
            }
            NeedUpdate::Merge { from, into } => {
                if from == into {
                    return Err(NeedError::NotDuplicate(from, into));
                }
                let source = self
                    .need(&from)
                    .ok_or_else(|| NeedError::UnknownNeed(from.clone()))?
                    .clone();
                let target = self
                    .need(&into)
                    .ok_or_else(|| NeedError::UnknownNeed(into.clone()))?
                    .clone();
                let source_terms = content_set(&source.description);
                let target_terms = content_set(&target.description);
                if source_terms.is_empty() || target_terms.is_empty() {
                    return Err(NeedError::NotDuplicate(from, into));
                }
                let shared = source_terms.intersection(&target_terms).count() as f64;
                let similarity =
                    shared / (source_terms.len() + target_terms.len() - shared as usize) as f64;
                if similarity < 0.5 {
                    return Err(NeedError::NotDuplicate(from, into));
                }
                if let Some(target) = self.need_mut(&into) {
                    for unit in source.evidence {
                        if !target.evidence.contains(&unit) {
                            target.evidence.push(unit);
                        }
                    }
                    target.progress = target.progress.max(source.progress);
                    if target.resolution == Resolution::Unresolved
                        && source.resolution != Resolution::Unresolved
                        && !target.evidence.is_empty()
                    {
                        target.resolution = source.resolution;
                    }
                    target.narrowed |= source.narrowed;
                    target.merged_from.push(from.clone());
                }
                self.needs.retain(|need| need.id != from);
                for need in &mut self.needs {
                    for dependency in &mut need.dependencies {
                        if *dependency == from {
                            *dependency = into.clone();
                        }
                    }
                }
                self.resequence();
                let change = NeedChange::Merged { from, into };
                self.changes.push(change.clone());
                self.revision += 1;
                Ok(change)
            }
            NeedUpdate::Prune { id } => {
                let need = self
                    .need(&id)
                    .ok_or_else(|| NeedError::UnknownNeed(id.clone()))?
                    .clone();
                let merged_duplicate = !need.merged_from.is_empty() && need.is_open();
                if need.is_open() && !merged_duplicate {
                    return Err(NeedError::UnresolvedPrune(id));
                }
                self.needs.retain(|entry| entry.id != id);
                for entry in &mut self.needs {
                    entry.dependencies.retain(|dependency| dependency != &id);
                }
                self.resequence();
                let change = NeedChange::Pruned { need: id };
                self.changes.push(change.clone());
                self.revision += 1;
                Ok(change)
            }
        }
    }

    fn resequence(&mut self) {
        for (ordinal, need) in self.needs.iter_mut().enumerate() {
            need.sequence = u32::try_from(ordinal).unwrap_or(u32::MAX);
        }
    }

    /// Structural validation: unique ids, dense sequence, resolvable
    /// dependencies, acyclic graph, and evidence behind every resolution.
    pub fn validate(&self) -> Result<(), NeedError> {
        let mut ids = BTreeSet::new();
        for (ordinal, need) in self.needs.iter().enumerate() {
            if !ids.insert(need.id.as_str()) {
                return Err(NeedError::DuplicateNeed(need.id.clone()));
            }
            if need.sequence as usize != ordinal {
                return Err(NeedError::DuplicateNeed(need.id.clone()));
            }
            if need.resolution != Resolution::Unresolved && need.evidence.is_empty() {
                return Err(NeedError::MissingEvidence(need.id.clone()));
            }
            for dependency in &need.dependencies {
                if dependency == &need.id {
                    return Err(NeedError::SelfDependency(need.id.clone()));
                }
                if !self.needs.iter().any(|entry| &entry.id == dependency) {
                    return Err(NeedError::UnknownNeed(dependency.clone()));
                }
            }
        }
        self.check_acyclic()?;
        Ok(())
    }

    fn check_acyclic(&self) -> Result<(), NeedError> {
        fn walk(
            id: &str,
            edges: &BTreeMap<String, Vec<String>>,
            state: &mut BTreeMap<String, u8>,
        ) -> Result<(), NeedError> {
            match state.get(id) {
                Some(2) => return Ok(()),
                Some(1) => return Err(NeedError::Cycle(id.to_string())),
                _ => {}
            }
            state.insert(id.to_string(), 1);
            if let Some(dependencies) = edges.get(id) {
                for dependency in dependencies {
                    walk(dependency, edges, state)?;
                }
            }
            state.insert(id.to_string(), 2);
            Ok(())
        }

        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for need in &self.needs {
            edges.insert(need.id.clone(), need.dependencies.clone());
        }
        // 0 = unvisited, 1 = on stack, 2 = done.
        let mut state: BTreeMap<String, u8> = BTreeMap::new();
        for id in edges.keys() {
            walk(id, &edges, &mut state)?;
        }
        Ok(())
    }
}

/// Split a query into initial needs at explicit conjunctions.
///
/// The decomposition is deliberately syntactic: a coordinator may hand in a
/// better plan, but the default must never invent a need the query did not
/// ask for, and it must never return zero needs.
#[must_use]
pub fn decompose(query: &str, max: usize) -> Vec<String> {
    let trimmed = query.trim().trim_end_matches('?').trim();
    let mut parts = Vec::new();
    for segment in trimmed.split([';', '\n']) {
        let mut rest = segment;
        loop {
            if let Some(index) = rest.find(" and ") {
                parts.push(rest[..index].to_string());
                rest = &rest[index + 5..];
            } else {
                parts.push(rest.to_string());
                break;
            }
        }
    }
    let mut needs: Vec<String> = parts
        .into_iter()
        .map(|part| part.trim().trim_end_matches(',').trim().to_string())
        .filter(|part| !part.is_empty())
        .collect();
    needs.truncate(max.max(1));
    if needs.is_empty() {
        needs.push(trimmed.to_string());
    }
    needs
}
