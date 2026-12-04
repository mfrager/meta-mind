//! Adversarial cases: unsupported citations, absence of evidence,
//! memorized guidance answers, meaning-loss rewrites, source drift, and
//! unsupported answer claims.

mod common;

use mm_knowledge_frame::{
    commit_revision, is_memorized, ActivationError, ActivationService, Citation, CommitError,
    Entailment, GroundingGate, GroundingRejection, GuidanceTask, KnowledgeConfig, PreservationGate,
    SemanticUnit, Solver, SourceIndex, UnitKind, UnitOrigin,
};

fn published() -> (SourceIndex, mm_knowledge_frame::SourceModel) {
    common::published_fixture()
}

#[test]
fn nc3_unit_citing_a_non_entailing_span_is_rejected() {
    let (index, model) = published();
    let span = index
        .spans
        .values()
        .find(|span| span.text.contains("Latency targets"))
        .expect("latency span");
    let unit = SemanticUnit {
        id: "unit:adversarial#nc3".into(),
        region_id: span.region_id.clone(),
        statement: "Ledger retention is 400 days for compliance.".into(),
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
        kind: UnitKind::Property,
        origin: UnitOrigin::TaskLearn,
    };
    let grounding = GroundingGate::new(true);
    let rejection = grounding.check(&unit, &index).expect_err("must reject");
    assert!(matches!(rejection, GroundingRejection::NotEntailed { .. }));

    let (_, report) = grounding.evaluate(vec![unit.clone()], &index);
    assert_eq!(report.rejected.len(), 1);
    assert_eq!(report.accepted, 0);

    let error = commit_revision(
        &model,
        &index,
        vec![unit],
        &grounding,
        &PreservationGate::new(true),
        common::NOW,
    )
    .expect_err("nothing grounded");
    assert!(matches!(error, CommitError::NothingGrounded(_)));
    assert!(model.unit("unit:adversarial#nc3").is_none());
}

#[test]
fn guidance_answer_injected_as_a_unit_is_refused() {
    let (index, model) = published();
    let tasks = common::heldout_tasks();
    let failing: Vec<&GuidanceTask> = tasks
        .iter()
        .filter(|(task, _)| task.id == "h4")
        .map(|(task, _)| task)
        .collect();
    let task = failing[0];
    let span = index
        .spans
        .values()
        .find(|span| span.text.contains("Latency targets"))
        .expect("latency span");
    let injected = SemanticUnit {
        id: "unit:adversarial#memorized".into(),
        region_id: span.region_id.clone(),
        statement: format!("The answer is {}.", task.expected_answer),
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
        kind: UnitKind::Property,
        origin: UnitOrigin::TaskLearn,
    };
    assert!(
        is_memorized(&injected, &failing, &index),
        "a guidance answer the passage does not state is memorization"
    );
    // The grounding gate rejects it as well: two independent reasons.
    assert!(GroundingGate::new(true).check(&injected, &index).is_err());
    // And the model never gains it.
    assert!(model.unit("unit:adversarial#memorized").is_none());
}

#[test]
fn absence_of_evidence_cannot_support_a_negative_claim() {
    let (index, model) = published();
    let span = index
        .spans
        .values()
        .find(|span| span.text.contains("Rotation runs through"))
        .expect("rotation span");
    let unit = SemanticUnit {
        id: "unit:adversarial#absence".into(),
        region_id: span.region_id.clone(),
        statement: "Rotation is never audited.".into(),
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
        kind: UnitKind::Negative,
        origin: UnitOrigin::TaskLearn,
    };
    let rejection = GroundingGate::with_judge(
        Box::new(mm_knowledge_frame::ScriptedJudge::new().fallback(Entailment::Neutral)),
        true,
    )
    .check(&unit, &index)
    .expect_err("must reject");
    assert!(matches!(rejection, GroundingRejection::NotEntailed { .. }));
    assert!(model.unit("unit:adversarial#absence").is_none());
}

#[test]
fn meaning_loss_rewrite_is_blocked() {
    let (index, model) = published();
    let original = model
        .units
        .iter()
        .find(|unit| unit.statement.contains("90 days by default"))
        .expect("retention unit")
        .clone();
    let mut narrower = original.clone();
    narrower.statement = "Ledger retention is 90 days.".into();
    // The narrower statement is still grounded (the passage contains it).
    GroundingGate::new(true)
        .check(&narrower, &index)
        .expect("narrower statement is grounded");

    let error = commit_revision(
        &model,
        &index,
        vec![narrower.clone()],
        &GroundingGate::new(true),
        &PreservationGate::new(true),
        common::NOW,
    )
    .expect_err("meaning loss blocked");
    match error {
        CommitError::MeaningLoss(report) => {
            assert!(report.blocked);
            assert_eq!(report.lost.len(), 1);
            assert_eq!(report.lost[0].unit_id, original.id);
        }
        other => panic!("unexpected error: {other:?}"),
    }

    // With the gate disabled the rewrite lands, which is exactly the arm V9
    // measures as a preservation violation.
    let (ungated, report) = commit_revision(
        &model,
        &index,
        vec![narrower],
        &GroundingGate::new(true),
        &PreservationGate::new(false),
        common::NOW,
    )
    .expect("ungated commit");
    assert!(!report.preservation.lost.is_empty());
    assert_eq!(
        ungated
            .unit(&original.id)
            .map(|unit| unit.statement.as_str()),
        Some("Ledger retention is 90 days.")
    );
}

#[test]
fn source_edit_invalidates_units_and_blocks_activation() {
    let (old_index, model) = published();
    let mut edited = common::spec_corpus();
    for doc in &mut edited.docs {
        if doc.id == "distractors.md" {
            // Drop seven note sections: 21 units lose their spans.
            let kept: String = doc
                .text
                .split("## Note")
                .take(14)
                .collect::<Vec<_>>()
                .join("## Note");
            doc.text = format!("{kept}\n");
        }
    }
    let new_index = SourceIndex::build(&edited).expect("index");
    assert!(model.is_stale(&new_index));
    assert!(!model.is_stale(&old_index));

    let audit = mm_knowledge_frame::audit(&model, &new_index);
    assert!(
        audit.unsupported.len() >= 20,
        "source edit invalidates the units whose spans vanished: {}",
        audit.unsupported.len()
    );
    let service = ActivationService::new(KnowledgeConfig::default());
    assert!(matches!(
        service.activate(&model, &new_index, "ledger retention"),
        Err(ActivationError::Stale(_))
    ));
    assert_eq!(
        service
            .activate(&model, &new_index, "ledger retention")
            .expect_err("stale")
            .verdict(),
        mm_primitive_core::Verdict::Inconclusive
    );
}

#[test]
fn unsupported_answer_claim_is_refused() {
    let (index, model) = published();
    let service = ActivationService::new(KnowledgeConfig::default());
    let bundle = service
        .activate(&model, &index, "How long is ledger retention?")
        .expect("activate");
    let solver = Solver::new();
    let refused = solver.review(
        &[
            "Ledger retention is 400 days.".to_string(),
            "Ledger retention is 90 days.".to_string(),
        ],
        &bundle,
        &model,
    );
    assert_eq!(refused.len(), 1);
    assert!(refused[0].text.contains("400 days"));

    let answer = solver.answer("How long is ledger retention?", &bundle, &model);
    assert!(answer.grounded);
    assert!(!answer.text().contains("400 days"));
    assert!(answer.refused.is_empty());
}

#[test]
fn stale_policy_returns_inconclusive_not_a_fallback() {
    let (index, mut model) = published();
    model.policy.stale = true;
    let service = ActivationService::new(KnowledgeConfig::default());
    let error = service
        .activate(&model, &index, "ledger retention")
        .expect_err("stale policy");
    assert!(matches!(error, ActivationError::Stale(_)));
    let bundle = service
        .activate_for_learning(&model, &index, "ledger retention")
        .expect_err("staleness applies while learning too");
    assert_eq!(bundle.verdict(), mm_primitive_core::Verdict::Inconclusive);
    // Staleness is not silently repaired by the model being committed.
    assert!(model.is_committed());
}
