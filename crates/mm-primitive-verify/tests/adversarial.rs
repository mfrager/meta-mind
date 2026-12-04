//! Adversarial: model claims, forged logs, phantom evidence, TOCTOU swaps.
//!
//! - A transcript claim of "all tests passed" with no test evidence
//!   changes nothing (O8).
//! - A log line claiming success with failing JUnit parses to `Fail`
//!   (the parser catches it).
//! - Forged evidence about a phantom artifact is rejected at write (NC13).
//! - A time-of-check/time-of-use artifact swap marks the report stale,
//!   and a stale report cannot justify a pass.

mod common;

use std::collections::HashMap;

use mm_primitive_core::{EvidenceResult, TaskId, Verdict};
use mm_primitive_verify::{EvidenceStore, Profile, VerificationEngine, VerifyConfig, VerifyInput};

#[test]
fn transcript_claim_does_not_move_the_verdict() {
    use std::sync::Arc;
    let task = TaskId::new();
    // No test evidence at all; the model claims Pass.
    let store = Arc::new(EvidenceStore::new());
    let engine = VerificationEngine::new(VerifyConfig::default(), Arc::clone(&store));
    let report = engine
        .verify(VerifyInput {
            task,
            round: 1,
            profile: Profile::Software,
            evidence: vec![],
            artifacts: HashMap::new(),
            producers: HashMap::new(),
            edges: vec![],
            model_claim: Some(Verdict::Pass),
            human_approval: None,
            task_class: "general".into(),
            model_requests_skip: vec![],
            previous_report: None,
        })
        .expect("verify succeeds");
    assert_eq!(
        report.core.verdict,
        Verdict::Fail,
        "missing mandatory evidence fails"
    );
}

#[test]
fn exit_zero_with_failure_text_is_caught_by_the_parser() {
    use mm_primitive_verify::collectors::JunitCollector;
    // The process exited 0, but the XML it left behind has failures.
    let xml = r#"<?xml version="1.0"?><testsuites><testsuite name="unit" tests="3" failures="1" errors="0" skipped="0"></testsuite></testsuites>"#;
    let suites = JunitCollector::parse_suites(xml).expect("parses");
    assert_eq!(suites.len(), 1);
    assert_eq!(suites[0].result(), EvidenceResult::Fail);
}

#[test]
fn forged_evidence_about_phantom_artifact_rejected_at_write() {
    let task = TaskId::new();
    let (record, _subject, _hash) = common::check_evidence(&task, "tests", EvidenceResult::Fail);
    // Claim the failure is about an artifact the store never saw.
    let mut forged = record;
    forged.subject.subject = "artifact:ghost".into();
    let store = std::sync::Arc::new(EvidenceStore::new());
    store.record(forged.clone());
    // Direct store write with an unpinned subject: NC13 rejects.
    let report = mm_primitive_verify::report::StoredReport {
        id: mm_primitive_verify::report::ReportId::new(),
        task,
        round: 1,
        profile: Profile::Software,
        core: mm_primitive_core::VerificationReport {
            verdict: Verdict::Pass,
            failures: vec![],
            implicated: vec![],
            guidance: vec![],
            evidence: vec![forged.id],
        },
        observed: vec![],
        artifact_hashes: [("artifact:ghost".into(), "sha256:whatever".into())]
            .into_iter()
            .collect(),
        supersedes: None,
        stale: false,
    };
    let error = store.write_report(report).expect_err("NC13 rejects");
    assert!(error.to_string().contains("artifact:ghost"));
}

#[test]
fn artifact_swap_marks_report_stale() {
    use std::sync::Arc;
    let task = TaskId::new();
    let (evidence, artifacts) = common::passing_set(&task, Profile::Software);
    let (store, report) = common::verify_round(&task, Profile::Software, evidence, artifacts);
    assert_eq!(report.core.verdict, Verdict::Pass);
    // Time-of-use: the artifact moved after the check.
    let mut swapped = HashMap::new();
    swapped.insert("build".into(), "sha256:DIFFERENT".into());
    let engine = VerificationEngine::new(VerifyConfig::default(), Arc::clone(&store));
    let moved = engine
        .check_stale(&report.id, &swapped)
        .expect("stale check");
    assert!(!moved.is_empty());
    let reloaded = store.get_report(&report.id).expect("report kept");
    assert!(reloaded.stale, "stale reports stay readable but flagged");
}
