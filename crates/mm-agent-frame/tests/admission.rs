//! Publishing: task success never auto-publishes; provenance/license
//! required; review queue; versions immutable.

mod common;

use common::valid_candidate;

#[test]
fn task_success_never_auto_publishes() {
    // O10: a task success is not independent validation. `independent=false`
    // refuses even a fully-evidenced candidate.
    let candidate = valid_candidate("tool-search", mm_agent_frame::Family::Tool);
    let mut registry = mm_agent_frame::Registry::new();
    let error = registry
        .publish(&candidate, false, false, "1.0.0")
        .expect_err("task success alone must not publish");
    assert_eq!(error, mm_agent_frame::PublishError::NoIndependentValidation);
}

#[test]
fn provenance_and_license_required() {
    let mut candidate = valid_candidate("code-adapt", mm_agent_frame::Family::Code);
    candidate.provenance = String::new();
    let mut registry = mm_agent_frame::Registry::new();
    assert_eq!(
        registry
            .publish(&candidate, true, false, "1.0.0")
            .expect_err("no provenance"),
        mm_agent_frame::PublishError::ProvenanceMissing
    );
    let mut candidate = valid_candidate("code-adapt", mm_agent_frame::Family::Code);
    candidate.license = String::new();
    assert_eq!(
        registry
            .publish(&candidate, true, false, "1.0.0")
            .expect_err("no license"),
        mm_agent_frame::PublishError::LicenseMissing
    );
}

#[test]
fn online_path_needs_human_review() {
    let candidate = valid_candidate("math-induct", mm_agent_frame::Family::Math);
    let mut registry = mm_agent_frame::Registry::new();
    assert_eq!(
        registry
            .publish(&candidate, true, true, "1.0.0")
            .expect_err("no approver"),
        mm_agent_frame::PublishError::ReviewRequired
    );
    let mut approved = valid_candidate("math-induct", mm_agent_frame::Family::Math);
    approved.approver = Some("operator:carol".into());
    let (_, published) = registry
        .publish(&approved, true, true, "1.0.0")
        .expect("approved publishes");
    assert_eq!(published.approver, "operator:carol");
}

#[test]
fn historical_tasks_resolve_exact_version() {
    let mut registry = mm_agent_frame::Registry::new();
    for version in ["1.0.0", "1.1.0"] {
        let candidate = valid_candidate("dev-compile", mm_agent_frame::Family::Dev);
        registry
            .publish(&candidate, true, false, version)
            .expect("publishes");
    }
    assert_eq!(
        registry.resolve("dev-compile", "1.0.0").unwrap().version,
        "1.0.0"
    );
    assert_eq!(
        registry.resolve("dev-compile", "1.1.0").unwrap().version,
        "1.1.0"
    );
}
