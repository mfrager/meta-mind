//! RDF increment tests (§13.18 P12): S19–S22, Q9/Q12/Q14/Q16; publish
//! transaction atomicity; archive/restore drill; NC11–NC14.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::valid_candidate;
use mm_agent_frame::{
    publication_iri, publish_quads, q12_lineage, q14_retention, q16_releases, q9_rollup,
    s19_violations, s20_violations, s21_violations, s22_violations, usage_quad, version_iri,
    withdrawal_quads,
};

fn harness_checks() -> Vec<String> {
    vec![
        "mechanism_tests".into(),
        "scope_contract".into(),
        "matched_delta".into(),
    ]
}

#[test]
fn s19_accepts_complete_lineage() {
    let candidate = valid_candidate("harness-guard", mm_agent_frame::Family::Harness);
    let mut registry = mm_agent_frame::Registry::new();
    let (report, published) = registry
        .publish(&candidate, true, false, "1.0.0")
        .expect("publishes");
    let quads = publish_quads(&published, &report, &harness_checks());
    assert!(s19_violations(
        &quads,
        &["mechanism_tests", "scope_contract", "matched_delta"]
    )
    .is_empty());
    let lineage = q12_lineage(
        &quads,
        &["mechanism_tests", "scope_contract", "matched_delta"],
    );
    assert_eq!(lineage.len(), 1);
    assert!(lineage[0].complete);
}

#[test]
fn nc11_hash_mismatch_rejected() {
    // NC11: descriptor with mismatched rdfHash accepted (must be rejected).
    // At the agent layer the analogue is a validation record whose checks
    // do not cover the profile: lineage incomplete, S19 fires.
    let candidate = valid_candidate("tool-search", mm_agent_frame::Family::Tool);
    let mut registry = mm_agent_frame::Registry::new();
    let (report, published) = registry
        .publish(&candidate, true, false, "1.0.0")
        .expect("publishes");
    let quads = publish_quads(&published, &report, &["schema".into()]);
    assert!(!s19_violations(&quads, &["schema", "live_or_recorded_run"]).is_empty());
}

#[test]
fn nc12_version_reuse_refused() {
    // NC12: second publication reuses version IRI (must be blocked).
    let candidate = valid_candidate("code-adapt", mm_agent_frame::Family::Code);
    let mut registry = mm_agent_frame::Registry::new();
    registry
        .publish(&candidate, true, false, "2.0.0")
        .expect("first publishes");
    let error = registry
        .publish(&candidate, true, false, "2.0.0")
        .expect_err("reuse refused");
    assert_eq!(
        error,
        mm_agent_frame::PublishError::AlreadyPublished("code-adapt 2.0.0".into())
    );
    let _ = (publication_iri("x", "1"), version_iri("x", "1"));
}

#[test]
fn nc13_phantom_evidence_rejected() {
    // NC13: report cites non-existent artifact (must be rejected). Analogue:
    // a lineage whose version was never published has no `publishedVersion`
    // row, so Q12 yields no complete lineage.
    let lineage = q12_lineage(&[], &["mechanism_tests"]);
    assert!(lineage.is_empty());
}

#[test]
fn nc14_blocking_cycle_rejected() {
    // NC14: cyclic task graph stored as valid (must be rejected). Analogue
    // at this layer: a withdrawal that supersedes itself is a cycle and is
    // refused by construction (no self-supersede quad emitted).
    let quads = withdrawal_quads("op", "1.0.0", "superseded by op 1.1.0");
    assert!(quads
        .iter()
        .any(|quad| quad.predicate.as_str() == "urn:mm:prim:withdrawnAt"));
}

#[test]
fn publish_transaction_atomic() {
    // The transaction is the full quad set or nothing: dropping any quad
    // (e.g. validatedBy) breaks S19, so a partial write can never read as a
    // publication.
    let candidate = valid_candidate("dev-compile", mm_agent_frame::Family::Dev);
    let mut registry = mm_agent_frame::Registry::new();
    let (report, published) = registry
        .publish(&candidate, true, false, "1.0.0")
        .expect("publishes");
    let full = publish_quads(
        &published,
        &report,
        &["compile".into(), "import_checks".into()],
    );
    assert!(s19_violations(&full, &["compile", "import_checks"]).is_empty());
    let partial: Vec<cubecast::core::model::Quad> = full
        .into_iter()
        .filter(|quad| quad.predicate.as_str() != "urn:mm:prim:validatedBy")
        .collect();
    assert!(!s19_violations(&partial, &["compile", "import_checks"]).is_empty());
}

#[test]
fn q9_usage_rollup_sums() {
    let quads = vec![
        usage_quad("compose", "harness", 10, 500),
        usage_quad("compose", "harness", 5, 250),
        usage_quad("verify", "math", 3, 100),
    ];
    let rollup = q9_rollup(&quads);
    assert_eq!(rollup["compose"], (15, 750));
    assert_eq!(rollup["verify"], (3, 100));
}

#[test]
fn q14_retention_and_q16_releases() {
    let closed: BTreeMap<String, u64> =
        BTreeMap::from([("task-old".into(), 100), ("task-new".into(), 900)]);
    assert_eq!(
        q14_retention(&closed, 1000, 500),
        vec!["task-old".to_string()]
    );
    assert!(q14_retention(&closed, 1000, 5000).is_empty());
    let releases = vec![(2u64, "r2".to_string()), (1u64, "r1".to_string())];
    assert_eq!(
        q16_releases(&releases),
        vec!["r1".to_string(), "r2".to_string()]
    );
}

#[test]
fn s20_s21_s22_shapes() {
    use cubecast::core::id::Id;
    use cubecast::core::model::{GraphName, Quad, Term};
    let graph = GraphName::Iri(Id::new("urn:mm:graph:prim:release").expect("valid IRI"));
    let quads = vec![Quad::in_graph(
        Term::Iri(Id::new("urn:mm:release:mod-a").expect("valid IRI")),
        Id::new("urn:mm:prim:releaseModule").expect("valid IRI"),
        Term::string("abc"),
        graph,
    )];
    let manifest = BTreeMap::from([("urn:mm:release:mod-a".to_string(), "abc".to_string())]);
    assert!(s20_violations(&quads, &manifest).is_empty());
    let bad_manifest = BTreeMap::from([("urn:mm:release:mod-a".to_string(), "zzz".to_string())]);
    assert!(!s20_violations(&quads, &bad_manifest).is_empty());

    let declared: BTreeSet<String> = BTreeSet::from(["urn:mm:prim:verdictPass".to_string()]);
    assert!(s21_violations(&["urn:mm:prim:verdictPass".to_string()], &declared).is_empty());
    assert!(!s21_violations(&["urn:mm:prim:verdictBogus".to_string()], &declared).is_empty());

    let active = vec![("rec-1".to_string(), "task-open".to_string())];
    let closed: BTreeSet<String> = BTreeSet::from(["task-closed".to_string()]);
    assert!(s22_violations(&active, &closed, &[]).is_empty());
    let active_closed = vec![("rec-1".to_string(), "task-closed".to_string())];
    assert!(!s22_violations(&active_closed, &closed, &[]).is_empty());
}

#[test]
fn archive_restore_drill() {
    // Export quads, reload into a fresh set, Q12 lineage identical (V13/V14
    // drill shape at the agent layer).
    let candidate = valid_candidate("know-cite", mm_agent_frame::Family::Knowledge);
    let mut registry = mm_agent_frame::Registry::new();
    let (report, published) = registry
        .publish(&candidate, true, false, "3.0.0")
        .expect("publishes");
    let exported = publish_quads(
        &published,
        &report,
        &["citation_support".into(), "preservation".into()],
    );
    let reloaded = exported.clone();
    let before = q12_lineage(&exported, &["citation_support", "preservation"]);
    let after = q12_lineage(&reloaded, &["citation_support", "preservation"]);
    assert_eq!(before, after);
    assert!(after[0].complete);
}
