//! Contract goldens (P8 exit artifact): a canonical source-model summary and
//! an activation bundle for the fixture corpus.
//!
//! The golden files live in `tests/goldens/` and are compared as JSON values,
//! so key ordering never decides a pass. Regenerate deliberately (never
//! automatically) after an intended model change.

mod common;

use std::collections::BTreeMap;

use mm_knowledge_frame::{ActivationService, KnowledgeConfig, Solver, SourceIndex, SourceModel};
use serde_json::{json, Value};

fn summary(model: &SourceModel, index: &SourceIndex) -> Value {
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for unit in &model.units {
        *kinds.entry(unit.kind.as_str().to_string()).or_default() += 1;
    }
    let commit = model.commit.as_ref().expect("published");
    json!({
        "source": {
            "id": model.source_id,
            "version": model.source_version,
            "hash": model.source_hash,
            "model_version": model.model_version,
            "policy_version": model.policy.version,
            "policy_granularity": model.policy.granularity.as_str(),
        },
        "counts": {
            "regions": index.regions.len(),
            "spans": index.spans.len(),
            "entities": model.entities.len(),
            "units": model.units.len(),
            "relations": model.relations.len(),
        },
        "units_by_kind": kinds,
        "stages": model.stages.iter().map(|stage| stage.stage.clone()).collect::<Vec<_>>(),
        "commit": {
            "sequence": commit.sequence,
            "grounding_accepted": commit.grounding_accepted,
            "grounding_rejected": commit.grounding_rejected,
            "meanings_lost": commit.meanings_lost,
        },
        "first_units": model
            .units
            .iter()
            .take(3)
            .map(|unit| json!({"statement": unit.statement, "kind": unit.kind.as_str(), "origin": unit.origin.as_str()}))
            .collect::<Vec<_>>(),
    })
}

fn activation(model: &SourceModel, index: &SourceIndex) -> Value {
    let service = ActivationService::new(KnowledgeConfig::default());
    let bundle = service
        .activate(model, index, "How long is ledger retention?")
        .expect("activate");
    let answer = Solver::new().answer("How long is ledger retention?", &bundle, model);
    json!({
        "fragments": bundle
            .model_fragments
            .iter()
            .map(|fragment| json!({"region": fragment.region_id, "units": fragment.unit_ids.len()}))
            .collect::<Vec<_>>(),
        "evidence": bundle
            .source_evidence
            .iter()
            .map(|evidence| evidence.span_id.clone())
            .collect::<Vec<_>>(),
        "budget_used": bundle.budget_used,
        "structure_truncated": bundle.structure_truncated,
        "fallback_to_source": bundle.fallback_to_source,
        "answer": {
            "grounded": answer.grounded,
            "claims": answer.claims.len(),
            "citations": answer.citations,
            "unresolved": answer.unresolved,
        },
    })
}

fn load(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).expect("golden json")
}

#[test]
fn golden_source_model() {
    let (index, model) = common::published_fixture();
    let expected = load("source_model.json");
    assert_eq!(summary(&model, &index), expected);
}

#[test]
fn golden_activation_bundle() {
    let (index, model) = common::published_fixture();
    let expected = load("activation.json");
    assert_eq!(activation(&model, &index), expected);
}
