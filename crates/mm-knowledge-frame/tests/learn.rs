//! Integration: construct → selflearn → tasklearn → answer guidance
//! questions with citations, plus resumable construct and stage provenance.

mod common;

use mm_knowledge_frame::{
    ActivationService, ConstructJob, KnowledgeConfig, RepresentationPolicy, Solver, SourceIndex,
};
use serde_json::Value;

fn corpus_index() -> SourceIndex {
    SourceIndex::build(&common::spec_corpus()).expect("index")
}

#[test]
fn construct_cites_every_unit_and_leaves_short_sentences() {
    let index = corpus_index();
    let config = KnowledgeConfig::default();
    let (draft, report) = mm_knowledge_frame::construct(
        &index,
        RepresentationPolicy::initial(&index.version),
        &config,
    );
    assert!(report.regions >= 25);
    assert!(report.entities > 0);
    assert!(report.units > 20);
    assert_eq!(report.uncited, 0, "every constructed unit is cited");
    assert!(!report.gaps.is_empty());
    assert!(mm_knowledge_frame::audit(&draft, &index)
        .unsupported
        .is_empty());
    assert!(
        !draft
            .units
            .iter()
            .any(|unit| unit.statement.contains("Keys roll")),
        "strict extraction skips the short sentence"
    );
    assert!(!draft.is_committed(), "construct yields a draft");
}

#[test]
fn construct_job_resumes_to_the_same_model() {
    let index = corpus_index();
    let config = KnowledgeConfig::default();
    let policy = RepresentationPolicy::initial(&index.version);

    let (one_pass, _) = ConstructJob::new(index.clone(), policy.clone()).finish(&config);

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("construct-job.json");
    let mut job = ConstructJob::new(index.clone(), policy);
    assert_eq!(job.step(2), 2);
    job.save(&path).expect("save");
    let mut resumed = ConstructJob::load(&path).expect("load");
    assert_eq!(resumed.remaining(), index.regions.len() - 2);
    while resumed.remaining() > 0 {
        resumed.step(3);
    }
    let (resumed_model, _) = resumed.finish(&config);

    assert_eq!(one_pass.units, resumed_model.units);
    assert_eq!(one_pass.entities, resumed_model.entities);
    assert_eq!(one_pass.relations, resumed_model.relations);

    let mut chunked = ConstructJob::new(index, RepresentationPolicy::initial("2026-11-30"));
    while chunked.step(1) > 0 {}
    let (chunked_model, _) = chunked.finish(&config);
    assert_eq!(one_pass.units, chunked_model.units);
}

#[test]
fn self_learn_deepens_and_links_without_task_signal() {
    let (index, model, _construct, self_report, _task) = common::learn_fixture();
    assert!(self_report.added >= 1, "thin/short cue repaired");
    assert!(self_report.linked >= 1, "fragmented entities connected");
    assert!(self_report.rejected == 0, "repaired units are grounded");

    // Self-learned units carry their origin and a live citation.
    let learned: Vec<_> = model
        .units
        .iter()
        .filter(|unit| unit.origin == mm_knowledge_frame::UnitOrigin::SelfLearn)
        .collect();
    assert!(!learned.is_empty());
    for unit in learned {
        assert!(!unit.citations.is_empty());
        assert!(index.span(&unit.citations[0].span_id).is_some());
    }
    // Links carry the shared region as evidence, no invented sentence.
    assert!(model
        .relations
        .iter()
        .any(|relation| relation.label == "co-described" && relation.unit_id.is_none()));
}

#[test]
fn task_learn_revises_implicated_regions_and_improves_guidance() {
    let (_index, _model, _construct, _self, report) = common::learn_fixture();
    assert!(report.guidance_tasks >= 10);
    assert!(report.failed_before >= 1, "the short-sentence task fails");
    assert!(
        report.failed_after < report.failed_before,
        "revision fixes the implicated task"
    );
    assert!(report.regions_revised >= 1);
    assert_eq!(report.memorized_rejected, 0);
    assert_eq!(report.policy_delta.failed, report.failed_before);
    assert_eq!(
        report.policy_delta.fixed,
        report.failed_before - report.failed_after
    );
}

#[test]
fn learned_model_answers_every_guidance_question_with_citations() {
    let (index, model, _construct, _self, _task) = common::learn_fixture();
    let model = common::publish(&model, &index);
    let config = KnowledgeConfig::default();
    let service = ActivationService::new(config);
    let solver = Solver::new();
    let questions = [
        ("How long is ledger retention?", "90 days"),
        ("What does eviction require?", "approved ticket"),
        ("Are anonymous reads permitted?", "not permitted"),
        ("How does eviction happen?", "renaming the active segment"),
        ("How long are audit segments retained?", "seven years"),
        ("Which service handles rotation?", "Keyring"),
        ("How often does archive compaction run?", "weekly"),
        ("What happens on legal hold?", "blocks deletion"),
        ("Who approves eviction?", "Steward"),
        ("Do keys roll?", "keys roll"),
    ];
    for (question, expected) in questions {
        let bundle = service
            .activate(&model, &index, question)
            .expect("activate");
        let answer = solver.answer(question, &bundle, &model);
        assert!(answer.grounded, "answer for `{question}` is grounded");
        assert!(
            mm_knowledge_frame::covers(expected, &answer),
            "`{question}` expects `{expected}`; got: {}",
            answer.text()
        );
        assert!(
            !answer.citations.is_empty(),
            "`{question}` cites source spans"
        );
        for citation in &answer.citations {
            assert!(index.span(citation).is_some(), "citations are live spans");
        }
        for claim in &answer.claims {
            assert!(!claim.support.is_empty(), "no unsupported claim is emitted");
        }
    }
}

#[test]
fn stage_provenance_is_recorded_in_order() {
    let (index, model, _, _, _) = common::learn_fixture();
    let stages: Vec<&str> = model
        .stages
        .iter()
        .map(|stage| stage.stage.as_str())
        .collect();
    assert_eq!(stages.first(), Some(&"construct"));
    assert!(stages.contains(&"self_learn"));
    assert!(stages.contains(&"commit"));
    for stage in &model.stages {
        assert_eq!(stage.source_version, index.version);
        assert_eq!(stage.source_hash, index.content_hash);
    }
    let commit = model.commit.as_ref().expect("committed");
    assert!(commit.sequence >= 1);
    assert_eq!(commit.meanings_lost, 0);
    assert!(commit.grounding_accepted > 0);
}

#[test]
fn model_serializes_and_reloads_identically() {
    let (index, model) = common::published_fixture();
    let json = serde_json::to_value(&model).expect("serialize");
    let back: mm_knowledge_frame::SourceModel = serde_json::from_value(json.clone()).expect("load");
    assert_eq!(back, model);
    assert!(back.is_committed());
    assert!(!back.is_stale(&index));
    let value: Value = json;
    assert_eq!(value["commit"]["meanings_lost"], 0);
}
