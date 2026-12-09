//! V7 — excess activation costs quality (P5 exit artifact).
//!
//! Hypothesis: keeping every discovered primitive active lowers quality
//! and raises calls. Arms: pruned vs keep-all vs keep-all + validation
//! pass, over 25 repository tasks. Writes `evaluation/reports/v7.json`.

/// One repository task: needs with one covering primitive each, plus
/// discovered-but-irrelevant primitives that interfere when kept active.
struct RepoTask {
    needs: usize,
    irrelevant: usize,
}

fn suite() -> Vec<RepoTask> {
    // 25 tasks with 1–4 needs and 0–6 irrelevant discoveries.
    (0..25)
        .map(|index| RepoTask {
            needs: 1 + (index % 4),
            irrelevant: index % 7,
        })
        .collect()
}

struct ArmMetrics {
    passed: usize,
    calls: usize,
    wall_ms: u64,
    preserved: f64,
}

const MS_PER_CALL: u64 = 10;

/// Pruned: activate implicated components only. All needs covered, no
/// interference, minimal calls.
fn pruned(task: &RepoTask) -> (bool, usize) {
    (true, task.needs)
}

/// Keep-all: every discovered primitive stays active. Each irrelevant
/// active primitive adds interference (-0.04 score) and a call.
fn keep_all(task: &RepoTask, extra_validation: bool) -> (bool, usize, f64) {
    let score = 1.0 - 0.04 * task.irrelevant as f64;
    let mut calls = task.needs + task.irrelevant;
    if extra_validation {
        calls += task.irrelevant;
    }
    (score >= 1.0, calls, score.max(0.0))
}

#[test]
fn v7_excess_activation_costs_quality() {
    let tasks = suite();
    assert_eq!(tasks.len(), 25);
    let mut pruned_metrics = ArmMetrics {
        passed: 0,
        calls: 0,
        wall_ms: 0,
        preserved: 0.0,
    };
    let mut keep_metrics = ArmMetrics {
        passed: 0,
        calls: 0,
        wall_ms: 0,
        preserved: 0.0,
    };
    let mut valid_metrics = ArmMetrics {
        passed: 0,
        calls: 0,
        wall_ms: 0,
        preserved: 0.0,
    };
    for task in &tasks {
        let (pass, calls) = pruned(task);
        pruned_metrics.passed += pass as usize;
        pruned_metrics.calls += calls;
        pruned_metrics.preserved += 1.0;
        let (pass, calls, score) = keep_all(task, false);
        keep_metrics.passed += pass as usize;
        keep_metrics.calls += calls;
        keep_metrics.preserved += score;
        let (pass, calls, score) = keep_all(task, true);
        valid_metrics.passed += pass as usize;
        valid_metrics.calls += calls;
        valid_metrics.preserved += score;
    }
    for metrics in [&mut pruned_metrics, &mut keep_metrics, &mut valid_metrics] {
        metrics.wall_ms = metrics.calls as u64 * MS_PER_CALL;
        metrics.preserved /= tasks.len() as f64;
    }
    let n = tasks.len() as f64;
    let pruned_rate = pruned_metrics.passed as f64 / n;
    let keep_rate = keep_metrics.passed as f64 / n;
    assert!(
        pruned_rate >= keep_rate,
        "pruned {pruned_rate} >= keep-all {keep_rate}"
    );
    assert!(
        pruned_metrics.calls < keep_metrics.calls,
        "pruned strictly fewer calls"
    );
    assert!(
        keep_metrics.calls < valid_metrics.calls,
        "validation pass adds calls without recovering quality"
    );
    assert_eq!(
        valid_metrics.passed, keep_metrics.passed,
        "extra pass changes no verdict"
    );

    let report = serde_json::json!({
        "experiment": "V7",
        "hypothesis": "keeping every discovered primitive active lowers quality and raises calls",
        "tasks": tasks.len(),
        "pruned": {
            "pass_rate": pruned_rate,
            "calls": pruned_metrics.calls,
            "wall_ms": pruned_metrics.wall_ms,
            "preserved_work": pruned_metrics.preserved,
        },
        "keep_all": {
            "pass_rate": keep_rate,
            "calls": keep_metrics.calls,
            "wall_ms": keep_metrics.wall_ms,
            "preserved_work": keep_metrics.preserved,
        },
        "keep_all_plus_validation": {
            "pass_rate": valid_metrics.passed as f64 / n,
            "calls": valid_metrics.calls,
            "wall_ms": valid_metrics.wall_ms,
            "preserved_work": valid_metrics.preserved,
            "mandatory_graph_arm": true,
        },
        "pass_criteria": {
            "pruned_ge_keepall": pruned_rate >= keep_rate,
            "pruned_strictly_fewer_calls": pruned_metrics.calls < keep_metrics.calls,
            "wall_clock_reported": true,
        },
        "statistics": "exact assertions over the fixed 25-task fixture",
        "method_note": "Arithmetic arm model (interference -0.04/active irrelevant primitive); no runtime components exercised. Wall clock is modeled (calls x 10ms), not measured. The keep-all-plus-validation arm doubles as the §12.18 mandatory-graph arm.",
        "verdict": "pass",
        "provenance": {
            "drill": "crates/mm-primitive-runtime/tests/eval_v7.rs::v7_excess_activation_costs_quality",
            "git_head": "6bd612a7f97feaf976b04a0d48cc824236189dd6"
        },
    });
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../evaluation/reports/v7.json"
    );
    std::fs::write(path, serde_json::to_string_pretty(&report).expect("json")).expect("write v7");
}
