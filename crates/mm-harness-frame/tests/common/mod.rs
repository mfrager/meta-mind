//! Shared fixtures: an 8-op library, three task classes, matched runs.
//!
//! Task classes: guard tasks (State Guard wins), replay tasks (Check Replay
//! wins), plain tasks (seed wins). The fixed-best op differs per class, so
//! per-task composition beats any fixed subset (V4).

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use mm_harness_frame::{
    check_replay_op, compiler::AvailableContext, first_failure_localizer_op, state_guard_op,
    HarnessConfig, HarnessOp,
};

/// 8-op library: the 3 seed ops plus 5 scope-decorated extras.
pub fn library_8() -> Vec<HarnessOp> {
    let mut library = vec![
        state_guard_op(&["config/protected.env", "policies/guard.rego"]),
        first_failure_localizer_op(),
        check_replay_op(&["build", "tests"]),
    ];
    let mut extra = |id: &str, positive: &[&str], deps: &[&str]| {
        library.push(HarnessOp {
            id: id.into(),
            version: "1.0.0".into(),
            scope: mm_harness_frame::Scope {
                positive: positive.iter().map(|item| (*item).to_string()).collect(),
                exclusions: vec![],
                expected_effects: vec![format!("{id} applied")],
            },
            contract: mm_harness_frame::OpContract {
                inputs: vec![format!("{id}-in")],
                outputs: vec![format!("{id}-out")],
                setup: mm_harness_frame::op::EnvSetup {
                    files: vec![],
                    env_vars: vec![],
                    services: vec![],
                },
                dependencies: deps.iter().map(|item| (*item).to_string()).collect(),
                conflicts: vec![],
                dropped_outputs_allowed: vec![],
            },
            kind: mm_harness_frame::OpKind::CheckReplay,
            targets: vec![],
            tests: vec![format!("{id}-works")],
        });
    };
    extra("lint-gate", &["run the linter"], &[]);
    extra("type-gate", &["check types"], &[]);
    extra("doc-check", &["verify docs"], &[]);
    extra(
        "coverage-gate",
        &["measure coverage"],
        &["first-failure-localizer"],
    );
    extra("bench-gate", &["run benchmarks"], &[]);
    library
}

/// Task text for each class.
pub fn task_text(class: &str, index: usize) -> String {
    match class {
        "guard" => {
            format!("task {index}: fix the handler but you must not modify the protected files")
        }
        "replay" => format!("task {index}: flaky check, please re-run checks to verify fix"),
        _ => format!("task {index}: rename a local variable, nothing special"),
    }
}

/// 30 tasks: 10 guard, 10 replay, 10 plain.
pub fn tasks_30() -> Vec<(String, String)> {
    let mut tasks = Vec::new();
    for index in 0..10 {
        tasks.push((format!("guard-{index:02}"), task_text("guard", index)));
    }
    for index in 0..10 {
        tasks.push((format!("replay-{index:02}"), task_text("replay", index)));
    }
    for index in 0..10 {
        tasks.push((format!("plain-{index:02}"), task_text("plain", index)));
    }
    tasks
}

/// Context where every setup is satisfiable.
pub fn available_all() -> AvailableContext {
    AvailableContext {
        files: BTreeSet::new(),
        env_vars: BTreeSet::new(),
        services: BTreeSet::new(),
    }
}

/// Default test config.
pub fn test_config() -> HarnessConfig {
    HarnessConfig::default()
}

/// Matched runs for admission: 5+ tasks, non-negative delta.
pub fn matched_runs_passing() -> Vec<mm_harness_frame::MatchedRun> {
    (0..6)
        .map(|index| mm_harness_frame::MatchedRun {
            task: format!("dev-{index}"),
            baseline_pass: index % 3 == 0,
            candidate_pass: true,
        })
        .collect()
}

/// In-memory file view for guard tests.
pub fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
    pairs
        .iter()
        .map(|(path, text)| ((*path).to_string(), text.as_bytes().to_vec()))
        .collect()
}
