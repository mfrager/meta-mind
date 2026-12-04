//! Shared P4 fixtures: evidence builders and one-call engine runs.

// Included in every P4 test binary; not every binary uses every helper.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Arc;

use mm_primitive_core::{
    Evidence, EvidenceId, EvidenceResult, EvidenceSource, EvidenceSubject, PrimitiveId, TaskId,
};
use mm_primitive_verify::{
    report::StoredReport, EvidenceStore, Profile, VerificationEngine, VerifyConfig, VerifyInput,
};

/// Evidence for one check with a pinned artifact hash. The evidence
/// subject names the check (the binding mechanism); the artifacts map
/// pins the same subject so staleness and NC13 see it.
pub fn check_evidence(
    task: &TaskId,
    check: &str,
    result: EvidenceResult,
) -> (Evidence, String, String) {
    let subject = check.to_string();
    let hash = format!("sha256:{check}-hash");
    (
        Evidence {
            id: EvidenceId::new(),
            task_id: *task,
            round: 1,
            source: EvidenceSource::TestRunner,
            result,
            subject: EvidenceSubject {
                subject: check.into(),
                kind: "check".into(),
            },
            command: Some(format!("run {check}")),
            exit_code: Some(i32::from(result != EvidenceResult::Pass)),
        },
        subject,
        hash,
    )
}

/// Run the engine with default config over one evidence set.
pub fn verify_round(
    task: &TaskId,
    profile: Profile,
    evidence: Vec<Evidence>,
    artifacts: HashMap<String, String>,
) -> (Arc<EvidenceStore>, StoredReport) {
    verify_round_full(task, profile, evidence, artifacts, HashMap::new(), vec![])
}

/// Full engine run with producers and skip requests.
pub fn verify_round_full(
    task: &TaskId,
    profile: Profile,
    evidence: Vec<Evidence>,
    artifacts: HashMap<String, String>,
    producers: HashMap<String, PrimitiveId>,
    model_requests_skip: Vec<String>,
) -> (Arc<EvidenceStore>, StoredReport) {
    let store = Arc::new(EvidenceStore::new());
    let engine = VerificationEngine::new(VerifyConfig::default(), Arc::clone(&store));
    let report = engine
        .verify(VerifyInput {
            task: *task,
            round: 1,
            profile,
            evidence,
            artifacts,
            producers,
            edges: vec![],
            model_claim: None,
            human_approval: None,
            task_class: "general".into(),
            model_requests_skip,
            previous_report: None,
        })
        .expect("verify succeeds");
    (store, report)
}

/// Build a passing evidence set for a profile's required checks.
pub fn passing_set(task: &TaskId, profile: Profile) -> (Vec<Evidence>, HashMap<String, String>) {
    let mut evidence = Vec::new();
    let mut artifacts = HashMap::new();
    for check in mm_primitive_verify::required_checks(profile) {
        let (record, subject, hash) = check_evidence(task, &check.0, EvidenceResult::Pass);
        evidence.push(record);
        artifacts.insert(subject, hash);
    }
    // Mandatory secret scan evidence (clean scan).
    let (record, subject, hash) = check_evidence(task, "secret_scan", EvidenceResult::Pass);
    evidence.push(record);
    artifacts.insert(subject, hash);
    (evidence, artifacts)
}
