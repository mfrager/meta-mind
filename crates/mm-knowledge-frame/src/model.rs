//! `SourceModel`: the persistent, revisable representation of one source.
//!
//! A model is a *draft* until it has been committed through the revision
//! path (grounding + preservation + publication record). Drafts are what the
//! learning stages edit; only a committed model can be activated (O10). The
//! source stays the authority for facts — a unit carries citations, never a
//! copied answer.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::policy::RepresentationPolicy;
use crate::source::SourceIndex;
use crate::unit::{SemanticUnit, UnitKind};

/// An entity the source talks about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entity {
    /// Entity id (`entity:ledger`).
    pub id: String,
    /// Canonical name.
    pub name: String,
    /// Spellings seen in the source.
    pub aliases: Vec<String>,
    /// Regions it appears in.
    pub region_ids: Vec<String>,
    /// Units that mention it.
    pub unit_ids: Vec<String>,
}

/// A cross-entity link kept at model level (so fragmented knowledge can be
/// connected without mutating the units that already explain it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRelation {
    /// Relation id.
    pub id: String,
    /// Source entity.
    pub from: String,
    /// Target entity.
    pub to: String,
    /// Label.
    pub label: String,
    /// Region the link was read from.
    pub region_id: String,
    /// Supporting unit, when the link came from a sentence.
    pub unit_id: Option<String>,
}

/// Raw extractor output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extraction {
    /// Entities.
    pub entities: Vec<Entity>,
    /// Units.
    pub units: Vec<SemanticUnit>,
}

/// Provenance for one learning stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageRecord {
    /// Stage name (`construct`, `self_learn`, `task_learn`).
    pub stage: String,
    /// Source version the stage read.
    pub source_version: String,
    /// Source content hash the stage read.
    pub source_hash: String,
    /// Model version produced.
    pub model_version: String,
    /// Units before / after.
    pub units_before: usize,
    /// Units after.
    pub units_after: usize,
    /// Input digest (region set or guidance task ids).
    pub input_hash: String,
    /// Output digest (unit ids added or revised).
    pub output_hash: String,
    /// Bounded human note.
    pub note: String,
}

/// The publication record that makes a revision authoritative.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitRecord {
    /// Monotonic sequence (1-based).
    pub sequence: u64,
    /// Parent model version, when this is a revision.
    pub parent: Option<String>,
    /// Grounding gate counts.
    pub grounding_accepted: usize,
    /// Grounding gate rejections.
    pub grounding_rejected: usize,
    /// Preservation-gate meanings lost (must be 0 to commit).
    pub meanings_lost: usize,
    /// Representation policy version in force.
    pub policy_version: u32,
    /// Commit timestamp (seconds since the Unix epoch).
    pub committed_at_epoch_s: u64,
}

/// A source model, draft or committed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceModel {
    /// Source id.
    pub source_id: String,
    /// Source version read at construct time.
    pub source_version: String,
    /// Source content hash read at construct time (the staleness key).
    pub source_hash: String,
    /// Model version (`0.1.0` draft, bumped on commit).
    pub model_version: String,
    /// Representation policy pinned to this model.
    pub policy: RepresentationPolicy,
    /// Entities.
    pub entities: Vec<Entity>,
    /// Units.
    pub units: Vec<SemanticUnit>,
    /// Cross-entity links.
    pub relations: Vec<ModelRelation>,
    /// Per-stage provenance.
    pub stages: Vec<StageRecord>,
    /// Publication record (`None` for a draft).
    pub commit: Option<CommitRecord>,
}

impl SourceModel {
    /// Build a draft from extraction output.
    #[must_use]
    pub fn draft(
        index: &SourceIndex,
        policy: RepresentationPolicy,
        extraction: Extraction,
    ) -> Self {
        let entities = attach_regions(index, extraction.entities);
        let relations = model_relations(&extraction.units);
        Self {
            source_id: index.source_id.clone(),
            source_version: index.version.clone(),
            source_hash: index.content_hash.clone(),
            model_version: "0.1.0".into(),
            policy,
            entities,
            units: extraction.units,
            relations,
            stages: Vec::new(),
            commit: None,
        }
    }

    /// True once the model has been published through the revision path.
    #[must_use]
    pub fn is_committed(&self) -> bool {
        self.commit.is_some()
    }

    /// True when the source moved since this model was built.
    #[must_use]
    pub fn is_stale(&self, index: &SourceIndex) -> bool {
        self.source_hash != index.content_hash
    }

    /// True when the pinned policy is marked stale.
    #[must_use]
    pub fn policy_stale(&self) -> bool {
        self.policy.stale
    }

    /// Unit by id.
    #[must_use]
    pub fn unit(&self, id: &str) -> Option<&SemanticUnit> {
        self.units.iter().find(|unit| unit.id == id)
    }

    /// Units of a region.
    #[must_use]
    pub fn units_in(&self, region_id: &str) -> Vec<&SemanticUnit> {
        self.units
            .iter()
            .filter(|unit| unit.region_id == region_id)
            .collect()
    }

    /// Regions that carry at least one unit.
    #[must_use]
    pub fn populated_regions(&self) -> BTreeSet<String> {
        self.units
            .iter()
            .map(|unit| unit.region_id.clone())
            .collect()
    }

    /// Units of a kind.
    #[must_use]
    pub fn units_of_kind(&self, kind: UnitKind) -> Vec<&SemanticUnit> {
        self.units.iter().filter(|unit| unit.kind == kind).collect()
    }

    /// Next patch version.
    #[must_use]
    pub fn next_version(&self) -> String {
        let mut parts = self.model_version.split('.');
        let major: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        let minor: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(1);
        let patch: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        format!("{major}.{minor}.{}", patch + 1)
    }

    /// Region ids referenced by units (sorted).
    #[must_use]
    pub fn regions(&self) -> BTreeSet<String> {
        self.populated_regions()
    }
}

fn attach_regions(index: &SourceIndex, mut entities: Vec<Entity>) -> Vec<Entity> {
    for entity in &mut entities {
        entity.region_ids = index
            .regions
            .iter()
            .filter(|region| {
                index.spans_of(&region.id).iter().any(|span| {
                    std::iter::once(&entity.name)
                        .chain(entity.aliases.iter())
                        .any(|name| span.text.to_lowercase().contains(&name.to_lowercase()))
                })
            })
            .map(|region| region.id.clone())
            .collect();
    }
    entities
}

fn model_relations(units: &[SemanticUnit]) -> Vec<ModelRelation> {
    let mut seen = BTreeSet::new();
    let mut relations = Vec::new();
    for unit in units {
        for relation in &unit.relations {
            let key = format!(
                "{}|{}|{}|{}",
                relation.from, relation.to, relation.label, unit.region_id
            );
            if !seen.insert(key) {
                continue;
            }
            relations.push(ModelRelation {
                id: format!(
                    "relation:{}:{}:{}",
                    relation.from, relation.to, relation.label
                ),
                from: relation.from.clone(),
                to: relation.to.clone(),
                label: relation.label.clone(),
                region_id: unit.region_id.clone(),
                unit_id: Some(unit.id.clone()),
            });
        }
    }
    relations
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_version_bumps_patch() {
        let mut model = SourceModel {
            source_id: "s".into(),
            source_version: "v1".into(),
            source_hash: "h".into(),
            model_version: "1.4.9".into(),
            policy: RepresentationPolicy::initial("v1"),
            entities: vec![],
            units: vec![],
            relations: vec![],
            stages: vec![],
            commit: None,
        };
        assert_eq!(model.next_version(), "1.4.10");
        model.model_version = "0.1.0".into();
        assert_eq!(model.next_version(), "0.1.1");
    }
}
