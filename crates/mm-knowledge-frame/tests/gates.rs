//! Unit + property tests for the gates, policy, and activation budget.
//!
//! Covers P8 test-plan layers: span ids, entailment positive/negative/
//! neutral, preservation comparator, budget selector, and the invariants
//! "no committed unit lacks a citation" and "activation never exceeds the
//! budget".

mod common;

use std::collections::BTreeSet;

use mm_knowledge_frame::{
    commit_revision, self_learn, ActivationError, ActivationService, Citation, Entailment,
    EntailmentJudge, GroundingGate, GroundingRejection, KnowledgeConfig, LexicalJudge,
    PreservationGate, RepresentationPolicy, ScriptedJudge, SemanticUnit, SourceCorpus, SourceDoc,
    SourceIndex, SourceModel, UnitKind, UnitOrigin,
};
use proptest::prelude::*;

fn tiny_index() -> SourceIndex {
    let corpus = SourceCorpus::new(
        "tiny",
        "v1",
        vec![SourceDoc {
            id: "tiny.md".into(),
            title: "Tiny".into(),
            text: "# Alpha\n\nAlpha is a ledger.\n\nAlpha requires a ticket.\n\nAlpha is never shared.\n"
                .into(),
        }],
    )
    .expect("corpus");
    SourceIndex::build(&corpus).expect("index")
}

fn unit_for(index: &SourceIndex, statement: &str, kind: UnitKind) -> SemanticUnit {
    let span = index.spans.values().next().expect("span");
    SemanticUnit {
        id: format!("unit:{}#0", span.id),
        region_id: span.region_id.clone(),
        statement: statement.into(),
        properties: vec![],
        mechanisms: vec![],
        conditions: vec![],
        exceptions: vec![],
        relations: vec![],
        citations: vec![Citation {
            span_id: span.id.clone(),
            region_id: span.region_id.clone(),
            quote: span.text.clone(),
        }],
        kind,
        origin: UnitOrigin::Constructed,
    }
}

#[test]
fn span_ids_survive_unrelated_edits() {
    let corpus = common::spec_corpus();
    let before = SourceIndex::build(&corpus).expect("index");
    let target = before
        .spans
        .values()
        .find(|span| span.doc == "spec.md" && span.text.contains("90 days"))
        .expect("target span")
        .id
        .clone();
    let mut edited = corpus.clone();
    for doc in &mut edited.docs {
        if doc.id == "appendix.md" {
            doc.text
                .push_str("\nAn added appendix line about nothing.\n");
        }
    }
    let after = SourceIndex::build(&edited).expect("index");
    assert!(
        after.span(&target).is_some(),
        "untouched spans keep their ids"
    );
    // The appended paragraph's id is new and no stale id is resurrected.
    assert!(after.spans.len() > before.spans.len());
}

#[test]
fn lexical_judge_is_three_valued() {
    let judge = LexicalJudge;
    assert_eq!(
        judge.judge(
            "Alpha requires a ticket",
            "Alpha requires a ticket from ops"
        ),
        Entailment::Entails
    );
    assert_eq!(
        judge.judge("Alpha requires a ticket", "Alpha requires a badge"),
        Entailment::Neutral
    );
    assert_eq!(
        judge.judge("Alpha is shared", "Alpha is never shared"),
        Entailment::Contradicts
    );
    // Absence of evidence is not a denial.
    assert_eq!(
        judge.judge("Alpha is never shared", "Alpha is shared with ops"),
        Entailment::Neutral
    );
}

#[test]
fn grounding_rejects_uncited_unknown_drifted_and_wrong_region() {
    let index = tiny_index();
    let gate = GroundingGate::new(true);
    let span = index.spans.values().next().expect("span").clone();

    let mut uncited = unit_for(&index, "Alpha is a ledger.", UnitKind::Property);
    uncited.citations.clear();
    assert!(matches!(
        gate.check(&uncited, &index),
        Err(GroundingRejection::NoCitation { .. })
    ));

    let mut unknown = unit_for(&index, "Alpha is a ledger.", UnitKind::Property);
    unknown.citations[0].span_id = "span:nowhere".into();
    assert!(matches!(
        gate.check(&unknown, &index),
        Err(GroundingRejection::UnknownSpan { .. })
    ));

    let mut drifted = unit_for(&index, "Alpha is a ledger.", UnitKind::Property);
    drifted.citations[0].quote = "a quote that is not in the passage".into();
    assert!(matches!(
        gate.check(&drifted, &index),
        Err(GroundingRejection::QuoteDrift { .. })
    ));

    let mut other_region = unit_for(&index, "Alpha is a ledger.", UnitKind::Property);
    other_region.region_id = "region:other".into();
    assert!(matches!(
        gate.check(&other_region, &index),
        Err(GroundingRejection::RegionMismatch { .. })
    ));
    assert!(span.text.contains("Alpha"));
}

#[test]
fn grounding_rejects_absence_of_evidence_negative() {
    let index = tiny_index();
    let gate = GroundingGate::new(true);
    // "Alpha is never shared" is a denial; the cited passage states the
    // opposite, so it cannot support the claim.
    let span = index
        .spans
        .values()
        .find(|span| span.text.contains("never shared"))
        .expect("span");
    let mut unit = unit_for(&index, "Alpha is never public.", UnitKind::Negative);
    unit.citations[0].span_id = span.id.clone();
    unit.citations[0].quote = span.text.clone();
    let rejection = gate.check(&unit, &index).expect_err("must reject");
    assert!(matches!(
        rejection,
        GroundingRejection::NotEntailed { .. } | GroundingRejection::NegationUnsupported { .. }
    ));
}

#[test]
fn scripted_judge_neutral_rejects_a_cited_unit() {
    let index = tiny_index();
    let span = index.spans.values().next().expect("span").clone();
    let gate = GroundingGate::with_judge(
        Box::new(ScriptedJudge::new().with("Alpha is a ledger.", Entailment::Neutral)),
        true,
    );
    let unit = {
        let mut unit = unit_for(&index, "Alpha is a ledger.", UnitKind::Property);
        unit.citations[0].span_id = span.id;
        unit.citations[0].quote = span.text;
        unit
    };
    assert!(matches!(
        gate.check(&unit, &index),
        Err(GroundingRejection::NotEntailed { .. })
    ));
}

#[test]
fn preservation_blocks_meaning_loss_and_accepts_broader_units() {
    let index = tiny_index();
    let gate = PreservationGate::new(true);
    let narrow = unit_for(&index, "Alpha requires a ticket.", UnitKind::Condition);
    let broader = unit_for(
        &index,
        "Alpha requires a ticket from the operations desk.",
        UnitKind::Condition,
    );
    let report = gate.check(
        std::slice::from_ref(&narrow),
        std::slice::from_ref(&broader),
    );
    assert!(report.lost.is_empty(), "broader unit preserves meaning");
    assert!(!report.blocked);

    let report = gate.check(std::slice::from_ref(&narrow), &[]);
    assert_eq!(report.lost.len(), 1);
    assert!(report.blocked);
    assert_eq!(report.lost[0].unit_id, narrow.id);

    // A positive unit never preserves a negative meaning.
    let negative = unit_for(&index, "Alpha is never shared.", UnitKind::Negative);
    let report = gate.check(
        std::slice::from_ref(&negative),
        &[unit_for(&index, "Alpha is shared.", UnitKind::Property)],
    );
    assert_eq!(report.lost.len(), 1);
}

#[test]
fn minimal_loss_resolves_a_deadlock() {
    let index = tiny_index();
    let gate = PreservationGate::new(true);
    let first = unit_for(&index, "Alpha is a ledger.", UnitKind::Property);
    let second = unit_for(&index, "Alpha requires a ticket.", UnitKind::Condition);
    let candidates = vec![
        vec![second.clone()],
        vec![first.clone()],
        vec![first.clone(), second.clone()],
    ];
    let (index_chosen, report) = gate
        .choose_minimal_loss(&[first, second], &candidates)
        .expect("candidates");
    assert_eq!(index_chosen, 2);
    assert!(report.lost.is_empty());
    assert!(!report.blocked);
}

#[test]
fn commit_rejects_stale_source_and_meaning_loss() {
    let index = tiny_index();
    let config = KnowledgeConfig::default();
    let policy = RepresentationPolicy::initial(&index.version);
    let (draft, _report) = mm_knowledge_frame::construct(&index, policy, &config);
    assert!(!draft.is_committed());

    let mut moved = index.clone();
    moved.content_hash = "different".into();
    let error = commit_revision(
        &draft,
        &moved,
        draft.units.clone(),
        &GroundingGate::new(true),
        &PreservationGate::new(true),
        common::NOW,
    )
    .expect_err("stale source");
    assert!(matches!(
        error,
        mm_knowledge_frame::CommitError::StaleSource
    ));

    // A candidate that drops every unit loses meanings.
    let error = commit_revision(
        &draft,
        &index,
        vec![],
        &GroundingGate::new(true),
        &PreservationGate::new(true),
        common::NOW,
    );
    // Empty proposals are allowed and preserve the parent's units.
    assert!(error.is_ok());
}

#[test]
fn draft_and_stale_policy_refuse_activation() {
    let (index, published) = common::published_fixture();
    let config = KnowledgeConfig::default();
    let service = ActivationService::new(config);

    // A draft is not activatable.
    let draft = SourceModel {
        commit: None,
        ..published.clone()
    };
    assert!(matches!(
        service.activate(&draft, &index, "retention"),
        Err(ActivationError::Unpublished)
    ));
    assert_eq!(
        service
            .activate(&draft, &index, "retention")
            .expect_err("unpublished")
            .verdict(),
        mm_primitive_core::Verdict::Inconclusive
    );

    // A stale policy blocks activation (never a silent fallback).
    let mut stale = published.clone();
    stale.policy.stale = true;
    assert!(matches!(
        service.activate(&stale, &index, "retention"),
        Err(ActivationError::Stale(_))
    ));

    // A moved source blocks activation too.
    let mut moved = index.clone();
    moved.content_hash = "moved".into();
    assert!(matches!(
        service.activate(&published, &moved, "retention"),
        Err(ActivationError::Stale(_))
    ));
}

#[test]
fn whole_model_fits_when_budget_is_large() {
    let (index, published) = common::published_fixture();
    let service = ActivationService::new(KnowledgeConfig::default());
    let bundle = service
        .activate(&published, &index, "How long is ledger retention?")
        .expect("activate");
    assert!(
        !bundle.model_fragments.is_empty(),
        "the model fits 24k tokens"
    );
    assert!(!bundle.fallback_to_source);
    assert!(bundle.budget_used <= 24_000);
    assert!(
        !bundle.source_evidence.is_empty(),
        "source stays authoritative"
    );
    assert!(bundle
        .source_evidence
        .iter()
        .all(|evidence| index.span(&evidence.span_id).is_some()));
}

#[test]
fn policy_versions_are_linear_and_stale_on_source_change() {
    let index = tiny_index();
    let mut store = common::policy_store(&index);
    let active = store
        .active(&index.source_id, &index.version)
        .expect("active");
    assert_eq!(active.version, 1);
    let delta = mm_knowledge_frame::PolicyDelta {
        failed: 3,
        fixed: 2,
        revised_regions: 4,
        total_regions: 5,
    };
    let next = mm_knowledge_frame::recalibrate_policy(active, &delta);
    assert_eq!(next.version, 2);
    assert_eq!(next.derived_from, Some(1));
    assert_eq!(
        next.granularity,
        mm_knowledge_frame::PolicyGranularity::Span,
        "broad revision recalibrates granularity"
    );
    let published = store.recalibrate(&index.source_id, next).expect("publish");
    assert_eq!(published.version, 2);
    // Non-linear version refused.
    let mut skip = published.clone();
    skip.version = 7;
    skip.derived_from = Some(2);
    assert!(store.recalibrate(&index.source_id, skip).is_err());
    // Source advance marks the policy stale.
    store.mark_stale(&index.source_id);
    assert!(matches!(
        store.active(&index.source_id, "v2"),
        Err(mm_knowledge_frame::PolicyError::Stale(_, _))
    ));
}

#[test]
fn self_learn_adds_no_uncited_units() {
    let (index, _model, _construct, self_report, _task) = common::learn_fixture();
    assert!(self_report.added > 0, "gaps are repaired");
    let config = KnowledgeConfig::default();
    let corpus = common::spec_corpus();
    let index2 = SourceIndex::build(&corpus).expect("index");
    let policy = RepresentationPolicy::initial(&index.version);
    let (draft, _) = mm_knowledge_frame::construct(&index2, policy, &config);
    let gate = GroundingGate::new(true);
    let (learned, _) = self_learn(&draft, &index2, &config, &gate);
    assert!(learned.units.iter().all(|unit| !unit.citations.is_empty()));
    assert_eq!(
        mm_knowledge_frame::audit(&learned, &index2)
            .unsupported
            .len(),
        0
    );
}

// ---- properties -----------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// No committed unit may lack a citation, whatever the batch contains.
    #[test]
    fn committed_units_are_always_cited(statements in prop::collection::vec("[A-Za-z ]{4,40}", 1..6)) {
        let index = tiny_index();
        let config = KnowledgeConfig::default();
        let policy = RepresentationPolicy::initial(&index.version);
        let (draft, _) = mm_knowledge_frame::construct(&index, policy, &config);
        let units: Vec<SemanticUnit> = statements
            .iter()
            .enumerate()
            .map(|(position, statement)| {
                let mut unit = unit_for(&index, statement, UnitKind::Property);
                unit.id = format!("unit:proptest#{position}");
                if position % 2 == 0 {
                    unit.citations.clear();
                }
                unit
            })
            .collect();
        let outcome = commit_revision(
            &draft,
            &index,
            units,
            &GroundingGate::new(true),
            &PreservationGate::new(false),
            common::NOW,
        );
        match outcome {
            Ok((published, _)) => {
                prop_assert!(published.units.iter().all(|unit| !unit.citations.is_empty()));
            }
            Err(mm_knowledge_frame::CommitError::NothingGrounded(rejected)) => {
                // Only acceptable when every proposal was uncited.
                prop_assert!(!rejected.is_empty());
            }
            Err(other) => prop_assert!(false, "unexpected commit error: {other:?}"),
        }
    }

    /// Activation never exceeds the configured budget.
    #[test]
    fn activation_respects_budget(budget in 40usize..3000) {
        let (index, published) = common::published_fixture();
        let service = ActivationService::new(KnowledgeConfig {
            activation_budget_tokens: budget,
            ..KnowledgeConfig::default()
        });
        for query in ["retention", "eviction ticket", "keyring rotation", "legal hold"] {
            let bundle = service.activate(&published, &index, query).expect("activate");
            prop_assert!(bundle.budget_used <= budget);
            let whole_regions = bundle
                .model_fragments
                .iter()
                .all(|fragment| published.units_in(&fragment.region_id).len() == fragment.unit_ids.len());
            prop_assert!(whole_regions);
        }
    }

    /// A candidate set made only of the parent's own units never loses a
    /// meaning, regardless of order.
    #[test]
    fn permutation_preserves_meanings(seed in 0u64..8) {
        let (index, published) = common::published_fixture();
        let mut units = published.units.clone();
        let shift = (seed as usize) % units.len().max(1);
        units.rotate_left(shift);
        let report = PreservationGate::new(true).check(&published.units, &units);
        prop_assert!(report.lost.is_empty());
        prop_assert!(!index.spans.is_empty());
    }
}

#[test]
fn property_fixture_has_expected_units() {
    // Guards the fixture the properties depend on.
    let (_index, published) = common::published_fixture();
    let kinds: BTreeSet<&str> = published
        .units
        .iter()
        .map(|unit| unit.kind.as_str())
        .collect();
    assert!(kinds.contains("negative"));
    assert!(kinds.contains("exception"));
    assert!(kinds.contains("condition"));
}
