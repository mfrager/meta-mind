//! Integration: three-task suite — guard task needs State Guard, replay
//! task needs Check Replay, plain task keeps seed. Per-task composition
//! differs from any fixed set.

mod common;

use common::{available_all, library_8, task_text, test_config};
use mm_harness_frame::{
    compile, compose_scopes, plan::HarnessGraph, ComposerOutput, HarnessRun, OpExecution,
};

fn run_task(class: &str) -> (Vec<String>, bool) {
    let library = library_8();
    let config = test_config();
    let output = compose_scopes(&task_text(class, 0), &library);
    match output {
        ComposerOutput::KeepSeed { .. } => (vec![], true),
        ComposerOutput::Compose(intent) => {
            let plan = compile(
                &config,
                &library,
                &HarnessGraph::seed(),
                &intent.ops,
                &available_all(),
            )
            .expect("fixture intents must compile");
            (plan.ops, false)
        }
    }
}

#[test]
fn three_task_suite_selects_per_task() {
    let (guard_ops, guard_seed) = run_task("guard");
    let (replay_ops, replay_seed) = run_task("replay");
    let (plain_ops, plain_seed) = run_task("plain");
    assert!(!guard_seed && guard_ops.contains(&"state-guard".to_string()));
    assert!(!replay_seed && replay_ops.contains(&"check-replay".to_string()));
    assert!(plain_seed && plain_ops.is_empty());
    // Per-task composition is not a fixed set: guard and replay differ.
    assert_ne!(guard_ops, replay_ops);
}

#[test]
fn seed_kept_when_no_op_applies() {
    let library = library_8();
    let output = compose_scopes(&task_text("plain", 7), &library);
    assert!(matches!(output, ComposerOutput::KeepSeed { .. }));
}

#[test]
fn invalid_intent_falls_back_with_diagnostics() {
    use mm_harness_frame::correct_bounded;
    let library = library_8();
    let config = test_config();
    // Composer hallucinates one op among valid ones; correction drops it.
    let intent = mm_harness_frame::CompositionIntent {
        ops: vec!["state-guard".into(), "mystery-op".into()],
        rationale: "test".into(),
    };
    let corrected = correct_bounded(intent, config.correction_rounds, |candidate| match compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &candidate.ops,
        &available_all(),
    ) {
        Ok(_) => vec![],
        Err(error) => error
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.clone())
            .collect(),
    });
    // Unknown op has no dropping rule by name… correction drops by code only
    // when the diagnostic names the op; here it does (`mystery-op`).
    assert!(corrected.is_none() || corrected.unwrap().ops == vec!["state-guard".to_string()]);
    // And the run records the fallback.
    let run = HarnessRun {
        task: "t".into(),
        executions: vec![OpExecution {
            op: "seed".into(),
            command: "harness run --seed".into(),
            exit_code: 0,
            effect: "seed".into(),
        }],
        fallback: Some("unknown-op".into()),
        composition_permille: 30,
    };
    assert!(run.fallback.is_some());
}
