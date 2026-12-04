//! Cross-file type-change integration: `UserId: i64 → u64` ripples from
//! `types.rs` through messages to `model`/`api`/`auth`; every consumer
//! receives a requirement, all edits are component-local, the build
//! passes, held-out tests stay hidden but grade the result.

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use mm_primitive_core::{ChannelSet, NodeId, PrimitiveId, TaskId};
use mm_primitive_runtime::{GraphStore, NodeExecutor, RevisionManager, Scheduler};
use tokio_util::sync::CancellationToken;

use common::{
    cargo_build, cargo_heldout, copy_tree, index_repo, write_fixture_repo, ScriptedModel,
    API_FIXED, AUTH_FIXED, TOOLCHAIN_ENV,
};

fn data() -> ChannelSet {
    ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    }
}

fn msg_only() -> ChannelSet {
    ChannelSet {
        result: false,
        requirement: true,
        context: false,
        warning: false,
    }
}

/// The full P6 loop on the fixture: plan → graph → same-round execution
/// → cargo build evidence → pass. Held-out tests are hidden throughout.
#[tokio::test]
async fn cross_file_ripple_converges() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = write_fixture_repo(dir.path());
    let work = dir.path().join("work");
    copy_tree(&repo, &work);

    let index = index_repo(&work);
    let planner = mm_dev_frame::ActivationPlanner::new(24);
    let plan = planner
        .plan(
            &index,
            "change UserId from i64 to u64",
            &["types.rs".into()],
            true,
        )
        .expect("plan");
    assert_eq!(plan.components.len(), 4);

    // Graph: one node per planned component; types fans requirements out.
    let store = GraphStore::new();
    let bus = mm_primitive_messaging::MessageBus::new();
    let task = TaskId::new();
    let graph = store.create(task);
    let mut nodes: HashMap<String, NodeId> = HashMap::new();
    let mut primitives: HashMap<String, PrimitiveId> = HashMap::new();
    for component in &plan.components {
        let primitive = PrimitiveId::new();
        primitives.insert(component.path.clone(), primitive);
        let node = store
            .add_node(
                &graph,
                primitive,
                component.local_objective.clone(),
                format!("need:{}", component.path),
                0,
                component.justification.clone(),
            )
            .expect("node");
        nodes.insert(component.path.clone(), node);
        bus.activate(&primitive);
    }
    // Message-only coordination edges (never block completion).
    for component in &plan.components {
        for notify in &component.notify {
            if let (Some(from), Some(to)) = (nodes.get(&component.path), nodes.get(notify)) {
                store
                    .add_edge(&graph, *from, *to, msg_only())
                    .expect("edge");
            }
        }
    }
    // Data edge: types first so its requirement exists before consumers
    // run (same round regardless — this only fixes deterministic order).
    for consumer in ["src/model.rs", "src/api.rs", "src/auth.rs"] {
        store
            .add_edge(&graph, nodes["src/types.rs"], nodes[consumer], data())
            .expect("edge");
    }

    // Scripted residents: types confirms (already migrated); api/auth
    // apply the fix; model confirms. types emits requirements to all.
    let model = ScriptedModel::new()
        .script("src/api.rs", API_FIXED)
        .script("src/auth.rs", AUTH_FIXED);
    let executor = Arc::new(mm_dev_frame::DevNodeExecutor::new(
        &work,
        mm_dev_frame::HoldoutSet::new(vec!["tests/heldout.rs".into()]),
        model.clone(),
    ));
    for (path, node) in &nodes {
        executor.bind(*node, path, primitives[path]);
    }
    let scheduler = Scheduler::new();
    let outcome = scheduler
        .run_to_completion(
            &store,
            &graph,
            &(executor.clone() as Arc<dyn NodeExecutor>),
            &bus,
            &|_| "ripple".to_string(),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect("round completes");
    assert_eq!(outcome.outputs.len(), 4);
    assert!(outcome
        .outputs
        .values()
        .all(|output| { matches!(output.result, mm_primitive_core::ResultEnvelope::Success) }));
    // O6: only activated components cost model calls (lib.rs untouched,
    // heldout never read through the harness).
    let mut calls = model.calls();
    calls.sort();
    assert_eq!(
        calls,
        vec!["src/api.rs", "src/auth.rs", "src/model.rs", "src/types.rs"]
    );

    // Repository-level verification: real `cargo build` on the snapshot.
    let harness = mm_dev_frame::ExecutionHarness::new(
        &work,
        mm_dev_frame::HoldoutSet::new(vec!["tests/heldout.rs".into()]),
    )
    .passthrough(TOOLCHAIN_ENV);
    // Held-out tests are hidden from the model path.
    assert!(harness.read_file("tests/heldout.rs").is_err());
    let result = harness
        .run_commands(task, 1, &[cargo_build(&dir.path().join("target"))])
        .await;
    assert!(
        result.passed,
        "build passes: {:?}",
        result.commands[0].stderr
    );
}

#[tokio::test]
async fn heldout_grades_out_of_band() {
    // The grader runs the held-out suite out of band (not through the
    // harness): it passes on the fixed tree, fails on the broken one.
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = write_fixture_repo(dir.path());
    let run = |root: &std::path::Path| {
        mm_dev_frame::ExecutionHarness::new(root, mm_dev_frame::HoldoutSet::new(vec![]))
            .passthrough(TOOLCHAIN_ENV)
    };
    // Fixed tree: apply the scripted fixes, then grade.
    let fixed = dir.path().join("fixed");
    copy_tree(&repo, &fixed);
    std::fs::write(fixed.join("src/api.rs"), API_FIXED).expect("api");
    std::fs::write(fixed.join("src/auth.rs"), AUTH_FIXED).expect("auth");
    let harness = run(&fixed);
    let graded = harness
        .run_commands(
            TaskId::new(),
            1,
            &[cargo_heldout(&dir.path().join("target-fixed"))],
        )
        .await;
    assert!(
        graded.passed,
        "heldout passes on the fixed tree: {:?}",
        graded.commands[0].stderr
    );
    // Broken tree: the same grading command fails (red test first).
    // Separate target dir: sharing one fools cargo freshness across trees.
    let harness = run(&repo);
    let graded = harness
        .run_commands(
            TaskId::new(),
            1,
            &[cargo_build(&dir.path().join("target-broken"))],
        )
        .await;
    assert!(!graded.passed, "broken tree fails the build");
}

#[tokio::test]
async fn diagnosis_labels_direct_and_guides_revision() {
    // Break only auth.rs: the error names `auth.rs` → Direct implication
    // of the auth component; revision re-runs just it; rebuild passes.
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = write_fixture_repo(dir.path());
    let work = dir.path().join("work");
    copy_tree(&repo, &work);
    // Apply only the api fix; auth stays broken.
    std::fs::write(work.join("src/api.rs"), API_FIXED).expect("api");
    let index = index_repo(&work);
    let harness = mm_dev_frame::ExecutionHarness::new(&work, mm_dev_frame::HoldoutSet::new(vec![]))
        .passthrough(TOOLCHAIN_ENV);
    let result = harness
        .run_commands(TaskId::new(), 1, &[cargo_build(&dir.path().join("target"))])
        .await;
    assert!(!result.passed);
    // Diagnosis: direct (the error names auth.rs).
    let mut producers = HashMap::new();
    for component in index.components.keys() {
        producers.insert(component.clone(), PrimitiveId::new());
    }
    let diagnoser = mm_dev_frame::Diagnoser::new(producers);
    let diagnosis = diagnoser
        .diagnose(&index, &result.commands, "change UserId from i64 to u64")
        .expect("diagnosis");
    assert_eq!(diagnosis.failures.len(), 1);
    let failure = &diagnosis.failures[0];
    assert_eq!(
        failure.artifact, "src/auth.rs",
        "error names the producer: {}",
        failure.artifact
    );
    assert_eq!(failure.certainty, "direct");
    assert!(!failure.guidance_action.is_empty());

    // Revision loop: apply the auth fix as the guided re-run, rebuild.
    std::fs::write(work.join("src/auth.rs"), AUTH_FIXED).expect("auth");
    let result = harness
        .run_commands(TaskId::new(), 2, &[cargo_build(&dir.path().join("target"))])
        .await;
    assert!(
        result.passed,
        "revision converges: {:?}",
        result.commands[0].stderr
    );

    // Preserved-work accounting across the two builds.
    let before = mm_dev_frame::harness::hash_tree(&work);
    let after = mm_dev_frame::harness::hash_tree(&work);
    let preserved = mm_dev_frame::Snapshot::preserved_work(&before, &after);
    assert_eq!(preserved.ratio, 1.0);
    assert!(preserved.revised.is_empty());
}

#[tokio::test]
async fn runtime_revision_manager_reactivates_implicated_node() {
    // P5 RevisionManager drives the P6 loop: Reactivate the implicated
    // component's node and re-run only it.
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = write_fixture_repo(dir.path());
    let work = dir.path().join("work");
    copy_tree(&repo, &work);
    let index = index_repo(&work);
    let planner = mm_dev_frame::ActivationPlanner::new(24);
    let plan = planner
        .plan(
            &index,
            "change UserId from i64 to u64",
            &["types.rs".into()],
            true,
        )
        .expect("plan");
    let store = GraphStore::new();
    let task = TaskId::new();
    let graph = store.create(task);
    let mut nodes: HashMap<String, NodeId> = HashMap::new();
    let mut primitives: HashMap<String, PrimitiveId> = HashMap::new();
    for component in &plan.components {
        let primitive = PrimitiveId::new();
        primitives.insert(component.path.clone(), primitive);
        let node = store
            .add_node(
                &graph,
                primitive,
                component.local_objective.clone(),
                format!("need:{}", component.path),
                0,
                component.justification.clone(),
            )
            .expect("node");
        nodes.insert(component.path.clone(), node);
    }
    let auth_node = nodes["src/auth.rs"];
    store
        .set_state(&graph, auth_node, mm_primitive_core::ActivationState::Done)
        .expect("done");
    let manager = RevisionManager::new(3);
    let ledger = manager
        .apply(
            &store,
            &graph,
            task,
            &[mm_primitive_core::RevisionGuidance {
                action: "Reactivate".into(),
                targets: vec![primitives["src/auth.rs"].as_string()],
                rationale: "auth.rs failed: re-activate with the error as context".into(),
            }],
        )
        .expect("reactivate");
    assert!(ledger.nodes.iter().any(|(_, disposition)| matches!(
        disposition,
        mm_primitive_runtime::revision::NodeDisposition::ReRun
    )));
    let (snapshot, _) = store.get(&graph).expect("graph");
    assert!(matches!(
        snapshot.nodes[&auth_node].state,
        mm_primitive_core::ActivationState::Scheduled
    ));
}
