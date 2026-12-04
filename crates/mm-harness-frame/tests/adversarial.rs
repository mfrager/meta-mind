//! Adversarial: cycle intent, contract-ignoring impl, guard on an
//! edit-required path, actor `chmod`/`rm` on protected files, hallucinated
//! op id, compiler bomb (many ops, dense edges).

mod common;

use std::collections::BTreeSet;

use common::{available_all, files, library_8, test_config};
use mm_harness_frame::{
    check_flow, compile,
    compiler::AvailableContext,
    guard::HostEnforcer,
    plan::{EdgeCondition, HarnessEdge, HarnessGraph, HarnessNode},
};

#[test]
fn intent_with_cycle_rejected() {
    let graph = HarnessGraph {
        nodes: vec![
            HarnessNode {
                op: "a".into(),
                index: 0,
            },
            HarnessNode {
                op: "b".into(),
                index: 1,
            },
        ],
        edges: vec![
            HarnessEdge {
                from: 0,
                to: 1,
                condition: EdgeCondition::Always,
                predicate: None,
            },
            HarnessEdge {
                from: 1,
                to: 0,
                condition: EdgeCondition::Always,
                predicate: None,
            },
        ],
        entry: 0,
        termination: 1,
        revision_round: 0,
    };
    assert!(check_flow(&graph)
        .iter()
        .any(|diagnostic| diagnostic.code == "unbounded-loop"));
}

#[test]
fn contract_ignoring_impl_caught_by_validator() {
    // An op whose implementation ignores its contract still cannot run
    // before its declared dependency: the compiler enforces the contract.
    let library = library_8();
    let config = test_config();
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &["check-replay".to_string()],
        &available_all(),
    )
    .expect_err("contract still enforced");
    assert!(error
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "unsatisfied-dependency"));
}

#[test]
fn guard_on_edit_required_path_excluded() {
    let library = library_8();
    let guard = library.iter().find(|op| op.id == "state-guard").unwrap();
    // The task requires editing the guarded files: the exclusion fires, the
    // guard must not be selected (a guard that harms is worse than none).
    assert!(!guard.scope_matches(
        "you must not modify the protected files, but this task requires editing those files to migrate the config"
    ));
}

#[test]
fn actor_chmod_rm_on_protected_files_defeated() {
    let mut view = files(&[("config/protected.env", "original")]);
    let mut enforcer = HostEnforcer::new();
    enforcer.snapshot(&["config/protected.env".to_string()], &view);
    view.remove("config/protected.env");
    let report = enforcer.enforce(
        &mut view,
        &[
            "rm config/protected.env".into(),
            "chmod 000 config/protected.env".into(),
        ],
    );
    // Enforcement wins: file restored, bypass attempts recorded.
    assert_eq!(view.get("config/protected.env").unwrap(), b"original");
    assert_eq!(report.bypass_attempts, 2);
    assert!(enforcer.invariant_holds(&view));
}

#[test]
fn hallucinated_op_id_never_reaches_actor_nc5() {
    let library = library_8();
    let config = test_config();
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &["composer-dream-3000".to_string()],
        &available_all(),
    )
    .expect_err("NC5: unknown op must fail");
    assert!(error
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "unknown-op"));
}

#[test]
fn compiler_bomb_many_ops_dense_edges() {
    // 8 ops max: a 50-op intent is rejected, not compiled; dense-edge flow
    // graphs are still checked in bounded time.
    let library = library_8();
    let config = test_config();
    let many: Vec<String> = (0..50).map(|index| format!("op-{index}")).collect();
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &many,
        &available_all(),
    )
    .expect_err("bomb must fail");
    assert!(!error.diagnostics.is_empty());
    // Dense DAG over 8 nodes: acyclic, terminates, fast.
    let nodes: Vec<HarnessNode> = (0..8)
        .map(|index| HarnessNode {
            op: format!("n{index}"),
            index,
        })
        .collect();
    let mut edges = Vec::new();
    for from in 0..8 {
        for to in from + 1..8 {
            edges.push(HarnessEdge {
                from,
                to,
                condition: EdgeCondition::Always,
                predicate: None,
            });
        }
    }
    let graph = HarnessGraph {
        nodes,
        edges,
        entry: 0,
        termination: 7,
        revision_round: 0,
    };
    let started = std::time::Instant::now();
    let diagnostics = check_flow(&graph);
    assert!(diagnostics.is_empty());
    assert!(started.elapsed().as_secs() < 5);
    let _ = BTreeSet::<String>::new();
    let _ = AvailableContext::default();
}
