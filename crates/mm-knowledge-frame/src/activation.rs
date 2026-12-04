//! Activation `A_B(M,q)` (P8 design 7, 8.6).
//!
//! The whole model is activated when it fits the budget; otherwise regions
//! are selected by relevance and added *whole*, so the activated structure
//! keeps its internal shape instead of collapsing into fragment soup. Direct
//! retrieval `R(D,q)` always accompanies the model: the source is the
//! authority, the model is the understanding.

use std::collections::BTreeSet;

use mm_primitive_core::Verdict;
use serde::{Deserialize, Serialize};

use crate::config::KnowledgeConfig;
use crate::gate::unit_tokens;
use crate::model::SourceModel;
use crate::policy::PolicyError;
use crate::source::{estimate_tokens, ContentHash, SourceIndex};
use crate::unit::{content_set, overlap};
/// One activated region's units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFragment {
    /// Region id.
    pub region_id: String,
    /// Region title (structure, not a summary).
    pub region_title: String,
    /// Units of the region, in presentation order.
    pub unit_ids: Vec<String>,
    /// Token weight of the fragment.
    pub tokens: usize,
}

/// One retrieved source passage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceEvidence {
    /// Span id.
    pub span_id: String,
    /// Region id.
    pub region_id: String,
    /// Passage text.
    pub text: String,
    /// Quote hash (`sha256:` of the passage) so the caller can verify it
    /// against the graph without trusting this struct.
    pub quote_hash: String,
}

/// The activation bundle handed to the solver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivatedKnowledge {
    /// Activated model structure.
    pub model_fragments: Vec<ModelFragment>,
    /// Direct evidence from the source.
    pub source_evidence: Vec<SourceEvidence>,
    /// Query aspects the activated material does not answer.
    pub unresolved_questions: Vec<String>,
    /// Tokens used (never above the budget).
    pub budget_used: usize,
    /// True when structure had to be truncated to stay in budget.
    pub structure_truncated: bool,
    /// True when only direct evidence fit.
    pub fallback_to_source: bool,
}

impl ActivatedKnowledge {
    /// Every span id reachable through the bundle.
    #[must_use]
    pub fn span_ids(&self) -> BTreeSet<String> {
        self.source_evidence
            .iter()
            .map(|evidence| evidence.span_id.clone())
            .collect()
    }
}

/// Activation refusals.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActivationError {
    /// The model was never published (drafts are not usable for tasks).
    #[error("source model is a draft; publish it before activation")]
    Unpublished,
    /// The source or its representation policy moved.
    #[error("source model is stale: {0}")]
    Stale(String),
    /// Nothing to activate.
    #[error("no source model material for `{0}`")]
    Unavailable(String),
}

impl ActivationError {
    /// The verdict an activation refusal contributes: never a pass (O8).
    #[must_use]
    pub fn verdict(&self) -> Verdict {
        Verdict::Inconclusive
    }

    /// Map a policy error into an activation refusal.
    #[must_use]
    pub fn from_policy(error: &PolicyError) -> Self {
        match error {
            PolicyError::Unknown(source) => Self::Unavailable(source.clone()),
            PolicyError::Stale(source, version) => Self::Stale(format!(
                "representation policy for `{source}` predates `{version}`"
            )),
            PolicyError::NonLinear(version) => {
                Self::Stale(format!("policy version {version} is not linear"))
            }
        }
    }
}

/// Whether the caller is a task path (publication required) or the learning
/// pipeline (drafts are evaluated while they are being built).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationMode {
    /// Task path: committed and fresh only.
    Task,
    /// Learning path: a draft may be evaluated against guidance tasks.
    Learning,
}

/// Activation service.
#[derive(Debug, Clone)]
pub struct ActivationService {
    config: KnowledgeConfig,
}

impl ActivationService {
    /// New service with the plan defaults.
    #[must_use]
    pub fn new(config: KnowledgeConfig) -> Self {
        Self { config }
    }

    /// Activate for a task.
    pub fn activate(
        &self,
        model: &SourceModel,
        index: &SourceIndex,
        query: &str,
    ) -> Result<ActivatedKnowledge, ActivationError> {
        self.activate_in(model, index, query, ActivationMode::Task)
    }

    /// Activate while learning (drafts allowed; staleness still refused).
    pub fn activate_for_learning(
        &self,
        model: &SourceModel,
        index: &SourceIndex,
        query: &str,
    ) -> Result<ActivatedKnowledge, ActivationError> {
        self.activate_in(model, index, query, ActivationMode::Learning)
    }

    fn activate_in(
        &self,
        model: &SourceModel,
        index: &SourceIndex,
        query: &str,
        mode: ActivationMode,
    ) -> Result<ActivatedKnowledge, ActivationError> {
        if mode == ActivationMode::Task && !model.is_committed() {
            return Err(ActivationError::Unpublished);
        }
        if model.policy_stale() {
            return Err(ActivationError::Stale(
                "representation policy is marked stale".into(),
            ));
        }
        if model.is_stale(index) {
            return Err(ActivationError::Stale(format!(
                "source `{}` moved from `{}`",
                model.source_id, model.source_version
            )));
        }
        if model.units.is_empty() {
            return Err(ActivationError::Unavailable(model.source_id.clone()));
        }
        let budget = self.config.activation_budget_tokens;
        let evidence = self.retrieve(model, index, query);
        let evidence_tokens: usize = evidence
            .iter()
            .map(|item| estimate_tokens(&item.text))
            .sum();
        let remaining = budget.saturating_sub(evidence_tokens);

        let populated: Vec<&crate::source::Region> = index
            .regions
            .iter()
            .filter(|region| !model.units_in(&region.id).is_empty())
            .collect();

        // Whole-model path: the model fits, so no selection is needed.
        let whole_tokens: usize = populated
            .iter()
            .map(|region| {
                estimate_tokens(&region.title)
                    + model
                        .units_in(&region.id)
                        .iter()
                        .map(|unit| unit_tokens(unit))
                        .sum::<usize>()
            })
            .sum();
        let mut structure_truncated = false;
        let mut fragments = Vec::new();
        if whole_tokens <= remaining {
            for region in &populated {
                fragments.push(fragment(model, region));
            }
        } else {
            let scored = self.rank_regions(model, &populated, query);
            let eligible: Vec<&crate::source::Region> = scored
                .iter()
                .filter(|region| model.units_in(&region.id).len() >= self.config.region_min_units)
                .copied()
                .collect();
            let candidates: &[&crate::source::Region] = if eligible.is_empty() {
                structure_truncated = true;
                &scored
            } else {
                &eligible
            };
            let mut used = 0usize;
            for region in candidates {
                let fragment = fragment(model, region);
                if used + fragment.tokens > remaining {
                    continue;
                }
                used += fragment.tokens;
                fragments.push(fragment);
            }
            if fragments.len() < candidates.len() {
                structure_truncated = true;
            }
        }

        let mut budget_used = evidence_tokens;
        budget_used += fragments
            .iter()
            .map(|fragment| fragment.tokens)
            .sum::<usize>();
        debug_assert!(budget_used <= budget);

        let unresolved_questions = unresolved(query, &fragments, model, &evidence);
        let fallback_to_source = fragments.is_empty();
        Ok(ActivatedKnowledge {
            model_fragments: fragments,
            source_evidence: evidence,
            unresolved_questions,
            budget_used,
            structure_truncated,
            fallback_to_source,
        })
    }

    fn rank_regions<'a>(
        &self,
        model: &SourceModel,
        regions: &[&'a crate::source::Region],
        query: &str,
    ) -> Vec<&'a crate::source::Region> {
        let query_words = content_set(query);
        let mut scored: Vec<(usize, &crate::source::Region)> = regions
            .iter()
            .map(|region| {
                let units = model.units_in(&region.id);
                let score = units
                    .iter()
                    .map(|unit| {
                        content_set(&unit.statement)
                            .intersection(&query_words)
                            .count()
                            * 4
                    })
                    .sum::<usize>()
                    + content_set(&region.title)
                        .intersection(&query_words)
                        .count()
                        * 2;
                (score, *region)
            })
            .collect();
        // Stable: score desc, then reading order.
        scored.sort_by(|left, right| {
            right
                .0
                .cmp(&left.0)
                .then(left.1.ordinal.cmp(&right.1.ordinal))
        });
        scored.into_iter().map(|(_, region)| region).collect()
    }

    fn retrieve(
        &self,
        model: &SourceModel,
        index: &SourceIndex,
        query: &str,
    ) -> Vec<SourceEvidence> {
        let cap = self.config.evidence_budget();
        let mut scored: Vec<(usize, &crate::source::Span)> = index
            .spans
            .values()
            .map(|span| (overlap(&span.text, query), span))
            .filter(|(score, _)| *score > 0)
            .collect();
        // Score, then reading order (the source is presented as it is
        // written, not alphabetically by path).
        scored.sort_by(|left, right| {
            right
                .0
                .cmp(&left.0)
                .then_with(|| {
                    let left_ordinal = index
                        .region(&left.1.region_id)
                        .map_or(u32::MAX, |region| region.ordinal);
                    let right_ordinal = index
                        .region(&right.1.region_id)
                        .map_or(u32::MAX, |region| region.ordinal);
                    left_ordinal.cmp(&right_ordinal)
                })
                .then(left.1.ordinal.cmp(&right.1.ordinal))
        });
        scored.truncate(4);
        if scored.is_empty() {
            // No lexical match: fall back to the first passage of the first
            // populated region so the solver still sees source authority.
            if let Some(region) = index
                .regions
                .iter()
                .find(|region| !model.units_in(&region.id).is_empty())
            {
                if let Some(span) = index.spans_of(&region.id).first() {
                    scored.push((0, span));
                }
            }
        }
        let mut used = 0usize;
        let mut evidence = Vec::new();
        for (_, span) in scored {
            let tokens = estimate_tokens(&span.text);
            if used + tokens > cap {
                continue;
            }
            used += tokens;
            evidence.push(SourceEvidence {
                span_id: span.id.clone(),
                region_id: span.region_id.clone(),
                text: span.text.clone(),
                quote_hash: ContentHash::of(span.text.as_bytes()),
            });
        }
        evidence
    }
}

fn fragment(model: &SourceModel, region: &crate::source::Region) -> ModelFragment {
    let mut units = model.units_in(&region.id);
    units.sort_by(|left, right| {
        model
            .policy
            .rank(left.kind.as_str())
            .cmp(&model.policy.rank(right.kind.as_str()))
            .then(left.id.cmp(&right.id))
    });
    let tokens =
        estimate_tokens(&region.title) + units.iter().map(|unit| unit_tokens(unit)).sum::<usize>();
    ModelFragment {
        region_id: region.id.clone(),
        region_title: region.title.clone(),
        unit_ids: units.iter().map(|unit| unit.id.clone()).collect(),
        tokens,
    }
}

fn unresolved(
    query: &str,
    fragments: &[ModelFragment],
    model: &SourceModel,
    evidence: &[SourceEvidence],
) -> Vec<String> {
    let mut covered: BTreeSet<String> = BTreeSet::new();
    for fragment in fragments {
        for id in &fragment.unit_ids {
            if let Some(unit) = model.unit(id) {
                covered.extend(content_set(&unit.statement));
            }
        }
    }
    for item in evidence {
        covered.extend(content_set(&item.text));
    }
    content_set(query)
        .into_iter()
        .filter(|word| !covered.contains(word))
        .map(|word| format!("no activated source support for `{word}`"))
        .collect()
}
