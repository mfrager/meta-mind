//! Contract: golden reports for software/math/navigation/knowledge.
//!
//! Inline snapshots pin the report JSON shape Phase 5 reads.

mod common;

use mm_primitive_core::{EvidenceResult, TaskId, Verdict};
use mm_primitive_verify::Profile;

#[test]
fn golden_software_pass() {
    let task = TaskId::new();
    let (evidence, artifacts) = common::passing_set(&task, Profile::Software);
    let (_, report) = common::verify_round(&task, Profile::Software, evidence, artifacts);
    assert_eq!(report.core.verdict, Verdict::Pass);
    // Evidence ids are random: snapshot the deterministic shape.
    insta::assert_json_snapshot!(
        serde_json::json!({
            "verdict": report.core.verdict,
            "failures": report.core.failures,
            "implicated": report.core.implicated,
            "guidance": report.core.guidance,
            "evidence_count": report.core.evidence.len(),
        }),
        @r###"
    {
      "evidence_count": 6,
      "failures": [],
      "guidance": [],
      "implicated": [],
      "verdict": "pass"
    }
    "###);
}

#[test]
fn golden_math_pass() {
    let task = TaskId::new();
    let (evidence, artifacts) = common::passing_set(&task, Profile::Math);
    let (_, report) = common::verify_round(&task, Profile::Math, evidence, artifacts);
    assert_eq!(report.core.verdict, Verdict::Pass);
    assert_eq!(report.profile, Profile::Math);
}

#[test]
fn golden_navigation_partial_is_inconclusive() {
    use std::collections::HashMap;
    let task = TaskId::new();
    // Only the need status lands; residual list + support matrix missing.
    // Mandatory scan is clean so the verdict is Inconclusive, not Fail.
    let (record, subject, hash) =
        common::check_evidence(&task, "need_status", EvidenceResult::Pass);
    let (scan, scan_subject, scan_hash) =
        common::check_evidence(&task, "secret_scan", EvidenceResult::Pass);
    let mut artifacts = HashMap::new();
    artifacts.insert(subject, hash);
    artifacts.insert(scan_subject, scan_hash);
    let (_, report) =
        common::verify_round(&task, Profile::Navigation, vec![record, scan], artifacts);
    assert_eq!(report.core.verdict, Verdict::Inconclusive);
}

#[test]
fn golden_knowledge_fail_shape() {
    let task = TaskId::new();
    let (mut evidence, mut artifacts) = common::passing_set(&task, Profile::Knowledge);
    let (record, subject, hash) =
        common::check_evidence(&task, "citation_support", EvidenceResult::Fail);
    evidence.push(record);
    artifacts.insert(subject, hash);
    let (_, report) = common::verify_round(&task, Profile::Knowledge, evidence, artifacts);
    assert_eq!(report.core.verdict, Verdict::Fail);
    insta::assert_json_snapshot!(report.core.failures, @r###"
    [
      "citation_support on citation_support (suspected)"
    ]
    "###);
}
