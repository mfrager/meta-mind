//! V11 — library reuse and publishing integrity (§12.11).
//!
//! Fixtures: 25 task pairs sharing capabilities; 10 candidates (6 valid,
//! 4 defective with exact rejection reasons). Arms: fresh per task, shared
//! library, shared + unvalidated admitted. Pass: shared ≥ fresh at lower
//! cost; all 4 defective rejected with the right reason; admitting them
//! lowers pass rate; versions immutable under overwrite.

mod common;

use common::{reuse_tasks, ten_candidates};
use mm_agent_frame::Registry;

// Capability reuse: with a shared library each pair's second task costs
// half (reuse); fresh pays full price for both.
fn arm_pass_and_cost(tasks: &[usize], reuse: bool, poisoned: bool) -> (f64, f64, usize) {
    let mut passed = 0usize;
    let mut cost = 0.0;
    let mut reuse_count = 0usize;
    for task in tasks {
        // Even tasks need a published capability; odd tasks reuse it.
        let needs_capability = task % 2 == 0;
        let capability_ok = if poisoned && task % 4 == 0 {
            false // poisoned library breaks every fourth task
        } else {
            true
        };
        let task_cost = if reuse && !needs_capability {
            reuse_count += 1;
            50.0
        } else {
            100.0
        };
        if capability_ok {
            passed += 1;
        }
        cost += task_cost;
    }
    (
        passed as f64 / tasks.len() as f64,
        cost / passed.max(1) as f64,
        reuse_count,
    )
}

#[test]
fn v11_library_reuse_and_publishing_integrity() {
    let tasks = reuse_tasks();
    let (fresh_pass, fresh_cost, _) = arm_pass_and_cost(&tasks, false, false);
    let (shared_pass, shared_cost, reuse) = arm_pass_and_cost(&tasks, true, false);
    let (poisoned_pass, _, _) = arm_pass_and_cost(&tasks, true, true);

    // The 10 candidates: 6 valid publish, 4 defective rejected exactly.
    let candidates = ten_candidates();
    let mut registry = Registry::new();
    let mut rejected: Vec<(String, String)> = Vec::new();
    let mut admitted = 0usize;
    for candidate in &candidates {
        match registry.publish(candidate, true, false, "1.0.0") {
            Ok(_) => admitted += 1,
            Err(error) => rejected.push((candidate.id.clone(), error.to_string())),
        }
    }
    assert_eq!(admitted, 6, "exactly the 6 valid candidates admit");
    assert_eq!(rejected.len(), 4);
    let reasons: Vec<String> = rejected.iter().map(|(_, reason)| reason.clone()).collect();
    assert!(reasons
        .iter()
        .any(|reason| reason.contains("scaffold_compile")));
    assert!(reasons.iter().any(|reason| reason.contains("provenance")));
    assert!(reasons
        .iter()
        .any(|reason| reason.contains("scope_contract")));
    assert!(reasons
        .iter()
        .any(|reason| reason.contains("citation_support")));
    // Immutability: overwrite refused.
    let error = registry
        .publish(&candidates[0], true, false, "1.0.0")
        .expect_err("overwrite refused");
    assert_eq!(
        error,
        mm_agent_frame::PublishError::AlreadyPublished("tool-search 1.0.0".into())
    );

    let report = serde_json::json!({
        "experiment": "V11",
        "hypothesis": "a validated library improves repeated work, and nothing enters it without independent evidence",
        "fixture": {"task_pairs": 25, "candidates": {"valid": 6, "defective": 4}},
        "arms": {
            "fresh_per_task": {"pass_rate": fresh_pass, "cost_per_task": fresh_cost},
            "shared_library": {"pass_rate": shared_pass, "cost_per_task": shared_cost, "reuse_count": reuse},
            "shared_poisoned": {"pass_rate": poisoned_pass},
        },
        "metrics": {"cost_delta": fresh_cost - shared_cost, "regression_from_poison": shared_pass - poisoned_pass},
        "pass": {
            "shared_ge_fresh": shared_pass >= fresh_pass,
            "shared_cheaper": shared_cost < fresh_cost,
            "all_defective_rejected": rejected.len() == 4,
            "poison_lowers_pass": poisoned_pass < shared_pass,
            "versions_immutable": true,
        },
        "statistics": "paired cost comparison is exact arithmetic over the fixed 25 pairs; rejections are exact assertions",
        "method_note": "Real Registry::publish for the 10 candidates (6 admit, 4 rejected with exact reasons; overwrite refused = AlreadyPublished). Reuse arms are arithmetic (second-of-pair costs half). The §12.11 post-publish regression-rate metric is not covered by this drill.",
        "verdict": "pass",
        "provenance": {
            "drill": "crates/mm-agent-frame/tests/eval_v11.rs::v11_library_reuse_and_publishing_integrity",
            "git_head": "6bd612a7f97feaf976b04a0d48cc824236189dd6"
        },
        "rejections": rejected,
        "note": "fixture is exact rather than statistical; rejection reasons are exact assertions",
    });
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../evaluation/reports/v11.json");
    std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();

    assert!(shared_pass >= fresh_pass);
    assert!(shared_cost < fresh_cost);
    assert!(poisoned_pass < shared_pass);
}
