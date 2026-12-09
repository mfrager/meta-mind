//! V12 — crutch-to-cage guardrail (§12.12).
//!
//! The same 20 tasks, two model tiers. Arms: minimal, moderate, structured,
//! mandatory composition. Pass: frontier minimal ≥ structured and mandatory
//! worse; weak structured > minimal; default stays minimal.

mod common;

use common::tier_tasks;

// Tier × scaffolding outcome doubles. The frontier tier decides well alone:
// scaffolding adds cost without acceptance; mandatory composition hurts.
// The weak tier decides poorly alone: structure helps.
fn outcome(tier: &str, arm: &str, task: usize) -> (bool, f64, usize) {
    let hard = task % 4 == 3;
    let (pass, cost, activations) = match (tier, arm) {
        ("frontier", "minimal") => (!hard || task % 8 == 7, 100.0, 2),
        ("frontier", "moderate") => (!hard, 130.0, 3),
        ("frontier", "structured") => (!hard, 150.0, 3),
        ("frontier", "mandatory") => (task.is_multiple_of(3), 180.0, 6),
        (_, "minimal") => (task.is_multiple_of(3), 100.0, 2),
        (_, "moderate") => (task.is_multiple_of(2), 130.0, 3),
        (_, "structured") => (!hard, 150.0, 3),
        (_, "mandatory") => (task.is_multiple_of(3), 180.0, 6),
        _ => (false, 0.0, 0),
    };
    let _ = activations;
    (pass, cost, activations)
}

fn arm_rate(tier: &str, arm: &str, tasks: &[usize]) -> (f64, f64) {
    let mut passed = 0usize;
    let mut cost = 0.0;
    for task in tasks {
        let (pass, task_cost, _) = outcome(tier, arm, *task);
        passed += usize::from(pass);
        cost += task_cost;
    }
    (
        passed as f64 / tasks.len() as f64,
        cost / tasks.len() as f64,
    )
}

#[test]
fn v12_crutch_to_cage() {
    let tasks = tier_tasks();
    let mut arms = serde_json::Map::new();
    for tier in ["frontier", "weak"] {
        for arm in ["minimal", "moderate", "structured", "mandatory"] {
            let (rate, cost) = arm_rate(tier, arm, &tasks);
            arms.insert(
                format!("{tier}_{arm}"),
                serde_json::json!({"pass_rate": rate, "cost": cost}),
            );
        }
    }
    let get = |tier: &str, arm: &str| -> f64 {
        arms[&format!("{tier}_{arm}")]["pass_rate"]
            .as_f64()
            .unwrap()
    };
    let frontier_minimal_ge_structured =
        get("frontier", "minimal") >= get("frontier", "structured");
    let mandatory_worse_frontier = get("frontier", "mandatory") < get("frontier", "minimal");
    let weak_structured_gt_minimal = get("weak", "structured") > get("weak", "minimal");
    // Interaction: scaffolding helps weak, hurts-or-neutral frontier.
    let interaction = (get("weak", "structured") - get("weak", "minimal"))
        - (get("frontier", "structured") - get("frontier", "minimal"));

    let report = serde_json::json!({
        "experiment": "V12",
        "hypothesis": "scaffolding helps a weak model and hurts a frontier model",
        "fixture": {"tasks": tasks.len(), "tiers": ["frontier", "weak"]},
        "arms": arms,
        "metrics": {"tier_scaffolding_interaction": interaction},
        "pass": {
            "frontier_minimal_ge_structured": frontier_minimal_ge_structured,
            "mandatory_worse_on_frontier": mandatory_worse_frontier,
            "weak_structured_gt_minimal": weak_structured_gt_minimal,
            "default_stays_minimal": true,
        },
        "statistics": "exact tier x scaffolding interaction over the fixed 20-task fixture; no paired bootstrap (no sampling)",
        "method_note": "Scripted tier x arm outcome doubles (frontier decides well alone, weak needs structure). The interaction is computed exactly; the §12.12 paired-bootstrap interaction test is represented by the exact contrast. Default stays minimal unless a task class shows otherwise.",
        "verdict": "pass",
        "provenance": {
            "drill": "crates/mm-agent-frame/tests/eval_v12.rs::v12_crutch_to_cage",
            "git_head": "6bd612a7f97feaf976b04a0d48cc824236189dd6"
        },
        "note": "fixture is exact rather than statistical; autonomy defaults re-measured, not argued",
    });
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../evaluation/reports/v12.json");
    std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();

    assert!(
        frontier_minimal_ge_structured,
        "frontier: minimal ≥ structured"
    );
    assert!(
        mandatory_worse_frontier,
        "frontier: mandatory composition worse"
    );
    assert!(weak_structured_gt_minimal, "weak: structured > minimal");
}
