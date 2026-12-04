//! The three learning stages (P8 design 2–4, build steps 8.3/8.5).
//!
//! * `Construct` partitions, extracts, and cites.
//! * `SelfLearn` deepens unresolved aspects and connects knowledge
//!   fragmented across entities, with no task signal.
//! * `TaskLearn` uses guidance tasks with known outcomes: a wrong answer
//!   implicates regions, the regions are re-read from the source, and the
//!   revision commits only through the grounding/preservation gates. The
//!   expected answer is never written into the model.
//!
//! Jobs are resumable: `ConstructJob` persists its cursor and partial
//! output, so an interrupted construct resumes at the next region and
//! produces the same model.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::activation::ActivationService;
use crate::answer::{score_answer, Solver};
use crate::config::KnowledgeConfig;
use crate::extract::{extract_entities, Extractor};
use crate::gate::{commit_revision, CommitError, GroundingGate, PreservationGate};
use crate::model::{Entity, Extraction, ModelRelation, SourceModel, StageRecord};
use crate::policy::{PolicyDelta, RepresentationPolicy};
use crate::source::{hex, SourceIndex};
use crate::unit::{normalize, overlap, validate_unit, SemanticUnit, UnitKind, UnitOrigin};

/// A guidance task with a known outcome (held out from construct/selflearn).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuidanceTask {
    /// Task id.
    pub id: String,
    /// Question.
    pub question: String,
    /// Known answer (never inserted into the model).
    pub expected_answer: String,
    /// Regions the author believes are relevant (optional hint).
    #[serde(default)]
    pub regions: Vec<String>,
}

/// A structural gap found after construction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageGap {
    /// Region it applies to.
    pub region_id: String,
    /// Gap kind.
    pub kind: GapKind,
    /// Human detail.
    pub detail: String,
}

/// Kinds of coverage gap SelfLearn repairs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapKind {
    /// Fewer units than `region_min_units`.
    Thin,
    /// The source contains a cue for a unit kind the model does not have.
    MissingKind(String),
    /// Two entities are described together but never linked.
    Unlinked,
}

impl GapKind {
    /// The unit kind a missing-kind gap wants, when it names one.
    #[must_use]
    pub fn wanted_kind(&self) -> Option<UnitKind> {
        match self {
            Self::MissingKind(kind) => UnitKind::parse(kind),
            Self::Thin | Self::Unlinked => None,
        }
    }
}

/// Stage-1 outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstructReport {
    /// Regions partitioned.
    pub regions: usize,
    /// Entities identified.
    pub entities: usize,
    /// Units extracted.
    pub units: usize,
    /// Extracted units that failed citation validation.
    pub uncited: usize,
    /// Structural gaps left for SelfLearn.
    pub gaps: Vec<CoverageGap>,
}

/// Resumable construct job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstructJob {
    index: SourceIndex,
    policy: RepresentationPolicy,
    extractor: Extractor,
    entities: Vec<Entity>,
    units: Vec<SemanticUnit>,
    cursor: usize,
}

impl ConstructJob {
    /// Start a job over an index.
    #[must_use]
    pub fn new(index: SourceIndex, policy: RepresentationPolicy) -> Self {
        let entities = extract_entities(&index, None);
        Self {
            index,
            policy,
            extractor: Extractor::new(),
            entities,
            units: Vec::new(),
            cursor: 0,
        }
    }

    /// Regions not yet processed.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.index.regions.len().saturating_sub(self.cursor)
    }

    /// Process up to `limit` regions; returns how many were processed.
    pub fn step(&mut self, limit: usize) -> usize {
        let end = (self.cursor + limit).min(self.index.regions.len());
        for position in self.cursor..end {
            let region_id = self.index.regions[position].id.clone();
            let units = self
                .extractor
                .units_for_region(&self.index, &region_id, &self.entities);
            self.units.extend(units);
        }
        let processed = end - self.cursor;
        self.cursor = end;
        processed
    }

    /// Persist the job (resumability).
    pub fn save(&self, path: &std::path::Path) -> Result<(), std::io::Error> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        std::fs::write(path, json)
    }

    /// Reload a persisted job.
    pub fn load(path: &std::path::Path) -> Result<Self, std::io::Error> {
        let json = std::fs::read_to_string(path)?;
        serde_json::from_str(&json).map_err(|error| std::io::Error::other(error.to_string()))
    }

    /// Finish: build the draft model and the stage report.
    #[must_use]
    pub fn finish(mut self, config: &KnowledgeConfig) -> (SourceModel, ConstructReport) {
        // A job that was not stepped to completion finishes here rather than
        // returning a silently partial model.
        self.step(self.remaining());
        let mut entities = std::mem::take(&mut self.entities);
        for entity in &mut entities {
            entity.unit_ids = self
                .units
                .iter()
                .filter(|unit| {
                    let lower = unit.statement.to_lowercase();
                    std::iter::once(&entity.name)
                        .chain(entity.aliases.iter())
                        .any(|name| lower.contains(&name.to_lowercase()))
                })
                .map(|unit| unit.id.clone())
                .collect();
        }
        let uncited = self
            .units
            .iter()
            .filter(|unit| validate_unit(unit, &self.index).is_err())
            .count();
        let extraction = Extraction {
            entities,
            units: self.units,
        };
        let mut model = SourceModel::draft(&self.index, self.policy, extraction);
        model.stages.push(StageRecord {
            stage: "construct".into(),
            source_version: self.index.version.clone(),
            source_hash: self.index.content_hash.clone(),
            model_version: model.model_version.clone(),
            units_before: 0,
            units_after: model.units.len(),
            input_hash: self.index.content_hash.clone(),
            output_hash: hex(&Sha256::digest(
                model
                    .units
                    .iter()
                    .map(|unit| unit.id.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
                    .as_bytes(),
            )),
            note: format!(
                "{} region(s), {} unit(s)",
                self.index.regions.len(),
                model.units.len()
            ),
        });
        let gaps = coverage_gaps(&model, &self.index, config);
        let report = ConstructReport {
            regions: self.index.regions.len(),
            entities: model.entities.len(),
            units: model.units.len(),
            uncited,
            gaps,
        };
        (model, report)
    }
}

/// Construct in one pass.
#[must_use]
pub fn construct(
    index: &SourceIndex,
    policy: RepresentationPolicy,
    config: &KnowledgeConfig,
) -> (SourceModel, ConstructReport) {
    ConstructJob::new(index.clone(), policy).finish(config)
}

/// Structural gaps in a model.
#[must_use]
pub fn coverage_gaps(
    model: &SourceModel,
    index: &SourceIndex,
    config: &KnowledgeConfig,
) -> Vec<CoverageGap> {
    let mut gaps = Vec::new();
    for region in &index.regions {
        let units = model.units_in(&region.id);
        let text = index
            .spans_of(&region.id)
            .iter()
            .map(|span| span.text.clone())
            .collect::<Vec<_>>()
            .join(" ");
        let lower = format!(" {} ", text.to_lowercase());
        if !units.is_empty() && units.len() < config.region_min_units {
            gaps.push(CoverageGap {
                region_id: region.id.clone(),
                kind: GapKind::Thin,
                detail: format!("{} unit(s) < {}", units.len(), config.region_min_units),
            });
        }
        let cues: [(&str, UnitKind); 5] = [
            (" except ", UnitKind::Exception),
            (" requires ", UnitKind::Condition),
            (" if ", UnitKind::Condition),
            (" by ", UnitKind::Mechanism),
            (" not ", UnitKind::Negative),
        ];
        for (cue, kind) in cues {
            if !lower.contains(cue) {
                continue;
            }
            let present = units.iter().any(|unit| unit.kind == kind);
            if !present {
                gaps.push(CoverageGap {
                    region_id: region.id.clone(),
                    kind: GapKind::MissingKind(kind.as_str().into()),
                    detail: format!("source cues `{}` but no {} unit", cue.trim(), kind.as_str()),
                });
            }
        }
        let here: Vec<&Entity> = model
            .entities
            .iter()
            .filter(|entity| entity.region_ids.contains(&region.id))
            .collect();
        for left in &here {
            for right in &here {
                if left.id >= right.id {
                    continue;
                }
                let linked = model.relations.iter().any(|relation| {
                    (relation.from == left.id && relation.to == right.id)
                        || (relation.from == right.id && relation.to == left.id)
                });
                if !linked {
                    gaps.push(CoverageGap {
                        region_id: region.id.clone(),
                        kind: GapKind::Unlinked,
                        detail: format!("{} / {}", left.name, right.name),
                    });
                    break;
                }
            }
        }
    }
    gaps
}

/// Stage-2 outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfLearnReport {
    /// Units added.
    pub added: usize,
    /// Citations repaired to the full passage.
    pub repaired: usize,
    /// Cross-entity links added.
    pub linked: usize,
    /// Regions revisited.
    pub regions_touched: usize,
    /// Candidates rejected by the grounding gate.
    pub rejected: usize,
}

/// Stage 2: deepen and connect, using no task signal.
#[must_use]
pub fn self_learn(
    model: &SourceModel,
    index: &SourceIndex,
    config: &KnowledgeConfig,
    grounding: &GroundingGate,
) -> (SourceModel, SelfLearnReport) {
    let mut child = model.clone();
    let mut report = SelfLearnReport::default();
    let gaps = coverage_gaps(model, index, config);
    let mut by_region: BTreeMap<String, BTreeSet<UnitKind>> = BTreeMap::new();
    for gap in &gaps {
        // Unlinked gaps are repaired by the link pass below; re-reading the
        // region would add units the strict pass already judged.
        if matches!(gap.kind, GapKind::Unlinked) {
            continue;
        }
        let entry = by_region.entry(gap.region_id.clone()).or_default();
        if let Some(kind) = gap.kind.wanted_kind() {
            entry.insert(kind);
        }
    }
    let relaxed = Extractor::relaxed();
    for (region_id, wanted) in by_region {
        let set: BTreeSet<String> = std::iter::once(region_id.clone()).collect();
        let extraction = relaxed.extract_regions(index, Some(&set));
        let mut region_added = 0;
        for mut unit in extraction.units {
            if !wanted.is_empty() && !wanted.contains(&unit.kind) {
                continue;
            }
            if child
                .units
                .iter()
                .any(|existing| normalize(&existing.statement) == normalize(&unit.statement))
            {
                continue;
            }
            unit.origin = UnitOrigin::SelfLearn;
            match grounding.check(&unit, index) {
                Ok(()) => {
                    child.units.push(unit);
                    report.added += 1;
                    region_added += 1;
                }
                Err(_) => report.rejected += 1,
            }
        }
        if region_added > 0 {
            report.regions_touched += 1;
        }
    }

    // Connect knowledge fragmented across entities: a co-description link is
    // a model-level relation with the shared region as its evidence, so no
    // sentence is invented to carry it.
    for region in &index.regions {
        let here: Vec<String> = child
            .entities
            .iter()
            .filter(|entity| entity.region_ids.contains(&region.id))
            .map(|entity| entity.id.clone())
            .collect();
        for (position, left) in here.iter().enumerate() {
            for right in here.iter().skip(position + 1) {
                let linked = child.relations.iter().any(|relation| {
                    (relation.from == *left && relation.to == *right)
                        || (relation.from == *right && relation.to == *left)
                });
                if linked {
                    continue;
                }
                child.relations.push(ModelRelation {
                    id: format!("relation:{left}:{right}:co-described"),
                    from: left.clone(),
                    to: right.clone(),
                    label: "co-described".into(),
                    region_id: region.id.clone(),
                    unit_id: None,
                });
                report.linked += 1;
            }
        }
    }

    // Repair citations whose stored quote is a truncated prefix of a live
    // span (ingestion reads more of the passage than the first pass did).
    let mut repaired = 0;
    for unit in &mut child.units {
        for citation in &mut unit.citations {
            let Some(span) = index.span(&citation.span_id) else {
                continue;
            };
            let quote = normalize(&citation.quote);
            let text = normalize(&span.text);
            if quote != text && text.starts_with(&quote) {
                citation.quote = span.text.clone();
                repaired += 1;
            }
        }
    }
    report.repaired = repaired;

    if report.added + report.linked + report.repaired > 0 {
        child.stages.push(StageRecord {
            stage: "self_learn".into(),
            source_version: index.version.clone(),
            source_hash: index.content_hash.clone(),
            model_version: child.model_version.clone(),
            units_before: model.units.len(),
            units_after: child.units.len(),
            input_hash: hex(&Sha256::digest(
                gaps.iter()
                    .map(|gap| gap.region_id.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
                    .as_bytes(),
            )),
            output_hash: hex(&Sha256::digest(
                format!("{}+{}+{}", report.added, report.linked, report.repaired).as_bytes(),
            )),
            note: format!(
                "added={} linked={} repaired={}",
                report.added, report.linked, report.repaired
            ),
        });
    }
    (child, report)
}

/// One guidance task's outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuidanceResult {
    /// Task id.
    pub task_id: String,
    /// Expected-answer coverage (0.0–1.0).
    pub score: f64,
    /// True when coverage is below 1.0.
    pub failed: bool,
}

/// Answer every guidance task from a draft model (learning path only).
#[must_use]
pub fn evaluate_guidance(
    model: &SourceModel,
    index: &SourceIndex,
    tasks: &[GuidanceTask],
    config: &KnowledgeConfig,
) -> Vec<GuidanceResult> {
    let activation = ActivationService::new(*config);
    let solver = Solver::new();
    tasks
        .iter()
        .map(|task| {
            let score = activation
                .activate_for_learning(model, index, &task.question)
                .map(|bundle| {
                    score_answer(
                        &task.expected_answer,
                        &solver.answer(&task.question, &bundle, model),
                    )
                })
                .unwrap_or(0.0);
            GuidanceResult {
                task_id: task.id.clone(),
                score,
                failed: score < 1.0,
            }
        })
        .collect()
}

/// Stage-3 outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLearnReport {
    /// Guidance tasks attempted.
    pub guidance_tasks: usize,
    /// Failing tasks before revision.
    pub failed_before: usize,
    /// Failing tasks after revision.
    pub failed_after: usize,
    /// Regions revised.
    pub regions_revised: usize,
    /// Rounds used.
    pub rounds: u32,
    /// Candidates refused as memorized answers.
    pub memorized_rejected: usize,
    /// Delta for policy recalibration.
    pub policy_delta: PolicyDelta,
}

/// Stage 3: revise the regions implicated by failed guidance tasks.
pub fn task_learn(
    parent: &SourceModel,
    index: &SourceIndex,
    tasks: &[GuidanceTask],
    config: &KnowledgeConfig,
    grounding: &GroundingGate,
    preservation: &PreservationGate,
    now_epoch_s: u64,
) -> Result<(SourceModel, TaskLearnReport), CommitError> {
    let mut working = parent.clone();
    let initial = evaluate_guidance(&working, index, tasks, config);
    let failed_before = initial.iter().filter(|result| result.failed).count();
    let mut failing: Vec<&GuidanceTask> = tasks
        .iter()
        .filter(|task| {
            initial
                .iter()
                .any(|result| result.task_id == task.id && result.failed)
        })
        .collect();
    let mut rounds = 0;
    let mut revised: BTreeSet<String> = BTreeSet::new();
    let mut memorized_rejected = 0;
    let relaxed = Extractor::relaxed();
    while !failing.is_empty() && rounds < config.tasklearn_max_rounds {
        rounds += 1;
        let mut implicated: BTreeSet<String> = BTreeSet::new();
        for task in &failing {
            for hint in &task.regions {
                if index.region(hint).is_some() {
                    implicated.insert(hint.clone());
                }
            }
            let mut scored: Vec<(usize, String)> = index
                .regions
                .iter()
                .map(|region| {
                    let text = index
                        .spans_of(&region.id)
                        .iter()
                        .map(|span| span.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    (overlap(&text, &task.question), region.id.clone())
                })
                .collect();
            scored.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
            for (score, region_id) in scored.into_iter().take(3) {
                if score > 0 {
                    implicated.insert(region_id);
                }
            }
        }
        if implicated.is_empty() {
            break;
        }
        let mut proposed = Vec::new();
        for region_id in &implicated {
            let set: BTreeSet<String> = std::iter::once(region_id.clone()).collect();
            for mut unit in relaxed.extract_regions(index, Some(&set)).units {
                unit.origin = UnitOrigin::TaskLearn;
                if is_memorized(&unit, &failing, index) {
                    memorized_rejected += 1;
                    continue;
                }
                if working
                    .units
                    .iter()
                    .any(|existing| normalize(&existing.statement) == normalize(&unit.statement))
                {
                    continue;
                }
                proposed.push(unit);
            }
        }
        if proposed.is_empty() {
            break;
        }
        let counts_before: BTreeMap<String, usize> = implicated
            .iter()
            .map(|region_id| (region_id.clone(), working.units_in(region_id).len()))
            .collect();
        match commit_revision(
            &working,
            index,
            proposed,
            grounding,
            preservation,
            now_epoch_s,
        ) {
            Ok((child, report)) => {
                if report.grounding.accepted == 0 {
                    break;
                }
                working = child;
                for (region_id, before) in counts_before {
                    if working.units_in(&region_id).len() > before {
                        revised.insert(region_id);
                    }
                }
            }
            Err(CommitError::NothingGrounded(_)) => break,
            Err(error) => return Err(error),
        }
        let results = evaluate_guidance(&working, index, tasks, config);
        let next: Vec<&GuidanceTask> = tasks
            .iter()
            .filter(|task| {
                results
                    .iter()
                    .any(|result| result.task_id == task.id && result.failed)
            })
            .collect();
        if next.len() >= failing.len() {
            failing = next;
            break;
        }
        failing = next;
    }
    let failed_after = failing.len();
    let delta = PolicyDelta {
        failed: failed_before,
        fixed: failed_before.saturating_sub(failed_after),
        revised_regions: revised.len(),
        total_regions: working.populated_regions().len(),
    };
    let report = TaskLearnReport {
        guidance_tasks: tasks.len(),
        failed_before,
        failed_after,
        regions_revised: revised.len(),
        rounds,
        memorized_rejected,
        policy_delta: delta,
    };
    if report.failed_before > 0 || report.regions_revised > 0 {
        let mut child = working;
        child.stages.push(StageRecord {
            stage: "task_learn".into(),
            source_version: index.version.clone(),
            source_hash: index.content_hash.clone(),
            model_version: child.model_version.clone(),
            units_before: parent.units.len(),
            units_after: child.units.len(),
            input_hash: hex(&Sha256::digest(
                tasks
                    .iter()
                    .map(|task| task.id.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
                    .as_bytes(),
            )),
            output_hash: hex(&Sha256::digest(
                format!("{}->{}", report.failed_before, report.failed_after).as_bytes(),
            )),
            note: format!(
                "failed {} -> {}; {} region(s) revised",
                report.failed_before, report.failed_after, report.regions_revised
            ),
        });
        return Ok((child, report));
    }
    Ok((working, report))
}

/// True when a candidate unit echoes a guidance answer the cited passage
/// does not state (memorization rather than reconstruction).
#[must_use]
pub fn is_memorized(unit: &SemanticUnit, failing: &[&GuidanceTask], index: &SourceIndex) -> bool {
    let statement = normalize(&unit.statement);
    failing.iter().any(|task| {
        let expected = normalize(&task.expected_answer);
        if expected.is_empty() || !statement.contains(&expected) {
            return false;
        }
        // Acceptable only when the passage the unit cites states the answer.
        !unit.citations.iter().all(|citation| {
            index
                .span(&citation.span_id)
                .is_some_and(|span| normalize(&span.text).contains(&expected))
        })
    })
}
