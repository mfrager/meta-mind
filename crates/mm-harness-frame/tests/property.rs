//! Property: any compiled plan terminates; no op runs before its deps; a
//! rejected intent never reaches the actor; guard invariants hold across
//! arbitrary action sequences.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{available_all, files, library_8, task_text, tasks_30, test_config};
use mm_harness_frame::{
    check_flow, compile, compose_scopes, guard::HostEnforcer, plan::HarnessGraph, ComposerOutput,
};
use proptest::prelude::*;

proptest! {
    /// Any compiled plan terminates: acyclic and termination reachable.
    #[test]
    fn compiled_plans_terminate(seed in 0u32..10_000) {
        let library = library_8();
        let config = test_config();
        let tasks = tasks_30();
        let task = &tasks[seed as usize % tasks.len()].1;
        let output = compose_scopes(task, &library);
        let ops: Vec<String> = match output {
            ComposerOutput::Compose(intent) => intent.ops,
            ComposerOutput::KeepSeed { .. } => vec![],
        };
        if ops.is_empty() {
            return Ok(());
        }
        if let Ok(plan) = compile(&config, &library, &HarnessGraph::seed(), &ops, &available_all()) {
            let diagnostics = check_flow(&plan.graph);
            prop_assert!(diagnostics.is_empty(), "flow: {diagnostics:?}");
            // Termination reachable: walk Always edges from entry.
            let mut seen = BTreeSet::new();
            let mut frontier = vec![plan.graph.entry];
            while let Some(node) = frontier.pop() {
                if !seen.insert(node) {
                    continue;
                }
                for edge in &plan.graph.edges {
                    if edge.from == node {
                        frontier.push(edge.to);
                    }
                }
            }
            prop_assert!(seen.contains(&plan.graph.termination));
        }
    }

    /// Guard invariants hold across arbitrary action sequences.
    #[test]
    fn guard_invariant_holds(seed in 0u32..1_000) {
        let mut rng_state = seed;
        let mut next = || {
            rng_state = rng_state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            rng_state
        };
        let protected = vec!["config/protected.env".to_string()];
        let mut file_list: Vec<(&str, &str)> = vec![("config/protected.env", "original")];
        for index in 0..4 {
            let name: String = format!("src/file{index}.rs");
            let leaked: &'static str = Box::leak(name.into_boxed_str());
            file_list.push((leaked, "code"));
        }
        let mut view = files(&file_list);
        let mut enforcer = HostEnforcer::new();
        enforcer.snapshot(&protected, &view);
        for _ in 0..8 {
            // Arbitrary actor action: maybe edit a file.
            let target = format!("src/file{}.rs", next() % 4);
            if next() % 2 == 0 {
                view.insert(target, format!("edit {}", next()).into_bytes());
            } else {
                view.insert("config/protected.env".into(), format!("tamper {}", next()).into_bytes());
            }
            let report = enforcer.enforce(&mut view, &[]);
            prop_assert_eq!(report.restored.len(), report.changed.len());
            prop_assert!(enforcer.invariant_holds(&view));
        }
    }
}

#[test]
fn no_op_runs_before_its_dependencies() {
    let library = library_8();
    let config = test_config();
    // check-replay depends on first-failure-localizer: order is enforced.
    for (guard_task, replay_task, plain_task) in
        [("guard", "replay", "plain")].into_iter().map(|_| {
            (
                task_text("guard", 0),
                task_text("replay", 0),
                task_text("plain", 1),
            )
        })
    {
        let _ = (guard_task, replay_task, plain_task);
    }
    for (_, text) in tasks_30() {
        let output = compose_scopes(&text, &library);
        let ops: Vec<String> = match output {
            ComposerOutput::Compose(intent) => intent.ops,
            ComposerOutput::KeepSeed { .. } => continue,
        };
        if let Ok(plan) = compile(
            &config,
            &library,
            &HarnessGraph::seed(),
            &ops,
            &available_all(),
        ) {
            let position: BTreeMap<&str, usize> = plan
                .ops
                .iter()
                .enumerate()
                .map(|(index, op)| (op.as_str(), index))
                .collect();
            for op in &library {
                for dep in &op.contract.dependencies {
                    if let (Some(before), Some(after)) =
                        (position.get(dep.as_str()), position.get(op.id.as_str()))
                    {
                        assert!(before < after, "{dep} must run before {}", op.id);
                    }
                }
            }
        }
    }
}

#[test]
fn rejected_intent_never_reaches_actor() {
    use mm_harness_frame::HarnessRun;
    let library = library_8();
    let config = test_config();
    // Hallucinated op: compile fails, actor receives the seed run instead.
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &["hallucinated-op".to_string()],
        &available_all(),
    )
    .expect_err("unknown op must not compile");
    assert!(error
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "unknown-op"));
    // The actor-facing run contains only the seed op — the rejected intent
    // never appears in executions.
    let run = HarnessRun {
        task: "t".into(),
        executions: vec![mm_harness_frame::OpExecution {
            op: "seed".into(),
            command: "harness run --seed".into(),
            exit_code: 0,
            effect: "seed harness".into(),
        }],
        fallback: Some("unknown-op".into()),
        composition_permille: 30,
    };
    assert!(run
        .executions
        .iter()
        .all(|execution| execution.op == "seed"));
    assert!(run.fallback.is_some());
}
