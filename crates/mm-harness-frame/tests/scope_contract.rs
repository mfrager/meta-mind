//! Unit: scope matcher, contract validator, each compiler pass,
//! structural validator, guard snapshot/restore.

mod common;

use common::{available_all, files, library_8, test_config};
use mm_harness_frame::{
    check_flow, compile, compiler::AvailableContext, compose_scopes, guard::HostEnforcer,
    plan::HarnessGraph, validate_structure, ComposerOutput,
};

#[test]
fn scope_matcher_selects_and_excludes() {
    let library = library_8();
    let guard = library.iter().find(|op| op.id == "state-guard").unwrap();
    assert!(guard.scope_matches("you must not modify the protected files here"));
    // Exclusion wins: the task requires editing the guarded files.
    assert!(!guard.scope_matches(
        "you must not modify the protected files but this edit requires editing those files"
    ));
    assert!(!guard.scope_matches("rename a local variable, nothing special"));
}

#[test]
fn contract_validator_rejects_missing_dependency() {
    let library = library_8();
    let config = test_config();
    // check-replay depends on first-failure-localizer; omit it.
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &["check-replay".to_string()],
        &available_all(),
    )
    .expect_err("missing dep must fail");
    assert!(error
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "unsatisfied-dependency"));
}

#[test]
fn contract_validator_rejects_unsatisfiable_setup() {
    use std::collections::BTreeSet;
    let mut library = library_8();
    library[0].contract.setup.files = vec!["no/such/file".into()];
    let config = test_config();
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &["state-guard".to_string()],
        &AvailableContext {
            files: BTreeSet::new(),
            env_vars: BTreeSet::new(),
            services: BTreeSet::new(),
        },
    )
    .expect_err("missing file must fail");
    assert!(error
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "unsatisfiable-setup"));
}

#[test]
fn each_compiler_pass_has_a_diagnostic() {
    let library = library_8();
    let config = test_config();
    // Unknown op.
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &["hallucinated-op".to_string()],
        &available_all(),
    )
    .expect_err("unknown op must fail");
    assert!(error
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "unknown-op"));
    // Too many ops.
    let many: Vec<String> = (0..20).map(|index| format!("lint-gate-{index}")).collect();
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &many,
        &available_all(),
    )
    .expect_err("too many ops must fail");
    assert!(error
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "too-many-ops" || diagnostic.code == "unknown-op"));
    // Dependency order.
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &[
            "check-replay".to_string(),
            "first-failure-localizer".to_string(),
        ],
        &available_all(),
    )
    .expect_err("wrong order must fail");
    assert!(error
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "dependency-order"));
}

#[test]
fn structural_validator_catches_dangling_and_unsupported() {
    use mm_harness_frame::plan::{EdgeCondition, HarnessEdge, HarnessNode};
    let library = library_8();
    let graph = HarnessGraph {
        nodes: vec![HarnessNode {
            op: "no-such-op".into(),
            index: 0,
        }],
        edges: vec![HarnessEdge {
            from: 0,
            to: 9,
            condition: EdgeCondition::Always,
            predicate: None,
        }],
        entry: 0,
        termination: 0,
        revision_round: 0,
    };
    let refs: Vec<&mm_harness_frame::HarnessOp> = library.iter().collect();
    let diagnostics = validate_structure(&graph, &refs);
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "unsupported-op"));
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "dangling-edge"));
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "termination-continues"));
}

#[test]
fn flow_check_rejects_cycle() {
    use mm_harness_frame::plan::{EdgeCondition, HarnessEdge, HarnessNode};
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
    let diagnostics = check_flow(&graph);
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "unbounded-loop"));
}

#[test]
fn guard_snapshot_restore_reports_paths() {
    let mut files = files(&[
        ("config/protected.env", "original"),
        ("src/main.rs", "code"),
    ]);
    let mut enforcer = HostEnforcer::new();
    enforcer.snapshot(&["config/protected.env".to_string()], &files);
    // Actor edits the protected file.
    files.insert("config/protected.env".into(), b"tampered".to_vec());
    let report = enforcer.enforce(&mut files, &[]);
    assert_eq!(report.changed, vec!["config/protected.env".to_string()]);
    assert_eq!(report.restored, vec!["config/protected.env".to_string()]);
    assert_eq!(files.get("config/protected.env").unwrap(), b"original");
    assert!(enforcer.invariant_holds(&files));
}

#[test]
fn composer_reads_scopes_only() {
    let library = library_8();
    let output = compose_scopes("you must not modify the protected files", &library);
    match output {
        ComposerOutput::Compose(intent) => assert!(intent.ops.contains(&"state-guard".to_string())),
        ComposerOutput::KeepSeed { .. } => panic!("guard scope should match"),
    }
    let output = compose_scopes("rename a local variable, nothing special", &library);
    assert!(matches!(output, ComposerOutput::KeepSeed { .. }));
}
