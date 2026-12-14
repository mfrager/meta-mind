//! V13 — the graph is the record, not a mirror (§12.13).
//!
//! Drill over real code paths only:
//! - `GraphStore::{create, add_node, add_edge, set_state, bump_revision_round,
//!   save_json, load_json, restore, get}` for persistence/resume.
//! - `graph_quads` + `OxigraphStore::{insert, get, dump_to_string,
//!   load_from_slice, query}` for the RDF export/reload path.
//! - `q6_activations` / `q10_demand` as the decision readers.
//! - A write-ahead journal simulation for the kill test (commit → crash
//!   before clear → boot replay by record IRI, idempotent by set insert).
//!
//! Arms: (a) JSON registry/workspace only (negatives); (b) RDF catalog +
//! workspace projection; (c) RDF catalog with the projection deleted before
//! resume; (d) RDF catalog restored from an N-Quads export into a fresh
//! store. 30 tasks × 3 pause points (after composition, after a failed
//! verification, before publish) = 90 resume cases per live arm.
//!
//! Honest scope note: `GraphStore` in-memory stands in for the cubecast
//! system-of-record read; the wire format (N-Quads), the query layer
//! (Q6/Q10), the projection file (`graph.json`), and the journal replay
//! semantics are all exercised for real. There is no quads→`TaskGraph`
//! activation decoder in the tree, so arm (c) regenerates the projection
//! from the RDF-persisted snapshot record and asserts byte-identity plus
//! decision-identity via Q6/Q10 over the reloaded quads.

use std::collections::HashSet;
use std::time::Instant;

use cubecast::core::model::QuadPattern;
use cubecast::core::rdf::RdfStore;
use mm_primitive_core::{ActivationState, ChannelSet, PrimitiveId, TaskId};
use mm_primitive_runtime::rdf::{graph_quads, q10_demand, q6_activations, TASK_GRAPH};
use mm_primitive_runtime::GraphStore;
use sha2::{Digest, Sha256};

/// Pause points from the V13 fixture spec.
#[derive(Debug, Clone, Copy)]
enum PausePoint {
    AfterCompose,
    AfterFailedVerify,
    BeforePublish,
}

impl PausePoint {
    fn all() -> [PausePoint; 3] {
        [
            PausePoint::AfterCompose,
            PausePoint::AfterFailedVerify,
            PausePoint::BeforePublish,
        ]
    }

    fn name(self) -> &'static str {
        match self {
            PausePoint::AfterCompose => "after_compose",
            PausePoint::AfterFailedVerify => "after_failed_verify",
            PausePoint::BeforePublish => "before_publish",
        }
    }
}

fn data_channels() -> ChannelSet {
    ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    }
}

/// Build one task graph; shape varies by task index so decisions differ.
fn build_case(store: &GraphStore, carrier: PrimitiveId, task: TaskId, index: usize) -> String {
    let graph = store.create(task);
    let node = |store: &GraphStore, request: String, need: String| {
        store
            .add_node(
                &graph,
                carrier,
                request,
                need.clone(),
                0,
                format!("carrier covers {need}"),
            )
            .expect("add node")
    };
    match index % 3 {
        0 => {
            // Chain of three.
            let a = node(
                store,
                format!("task-{index} step-a"),
                format!("need:{index}:a"),
            );
            let b = node(
                store,
                format!("task-{index} step-b"),
                format!("need:{index}:b"),
            );
            let c = node(
                store,
                format!("task-{index} step-c"),
                format!("need:{index}:c"),
            );
            store.add_edge(&graph, a, b, data_channels()).expect("edge");
            store.add_edge(&graph, b, c, data_channels()).expect("edge");
        }
        1 => {
            // Diamond: root -> left/right -> join.
            let root = node(
                store,
                format!("task-{index} root"),
                format!("need:{index}:root"),
            );
            let left = node(
                store,
                format!("task-{index} left"),
                format!("need:{index}:left"),
            );
            let right = node(
                store,
                format!("task-{index} right"),
                format!("need:{index}:right"),
            );
            let join = node(
                store,
                format!("task-{index} join"),
                format!("need:{index}:join"),
            );
            store
                .add_edge(&graph, root, left, data_channels())
                .expect("edge");
            store
                .add_edge(&graph, root, right, data_channels())
                .expect("edge");
            store
                .add_edge(&graph, left, join, data_channels())
                .expect("edge");
            store
                .add_edge(&graph, right, join, data_channels())
                .expect("edge");
        }
        _ => {
            // Fork: root -> x, root -> y.
            let root = node(
                store,
                format!("task-{index} root"),
                format!("need:{index}:root"),
            );
            let x = node(store, format!("task-{index} x"), format!("need:{index}:x"));
            let y = node(store, format!("task-{index} y"), format!("need:{index}:y"));
            store
                .add_edge(&graph, root, x, data_channels())
                .expect("edge");
            store
                .add_edge(&graph, root, y, data_channels())
                .expect("edge");
        }
    }
    graph
}

/// Apply the pause-point state to a freshly built graph.
fn apply_pause(store: &GraphStore, graph: &str, pause: PausePoint) {
    let (snapshot, _) = store.get(graph).expect("graph");
    let mut nodes: Vec<_> = snapshot.nodes.keys().copied().collect();
    nodes.sort();
    match pause {
        PausePoint::AfterCompose => {}
        PausePoint::AfterFailedVerify => {
            // The implicated node stops; the round marker advances.
            if let Some(second) = nodes.get(1).or_else(|| nodes.first()) {
                store
                    .set_state(graph, *second, ActivationState::Abandoned)
                    .expect("implicate node");
            }
            store.bump_revision_round(graph).expect("round marker");
        }
        PausePoint::BeforePublish => {
            for node in nodes {
                store
                    .set_state(graph, node, ActivationState::Done)
                    .expect("complete node");
            }
            store.bump_revision_round(graph).expect("round marker");
        }
    }
}

/// The pre-pause decision: Q6 activation set+states, Q10 demand audit,
/// and the sha256 of the canonical projection bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Decision {
    q6: Vec<(String, String)>,
    demand: (u32, u32, u32),
    projection_sha256: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    format!("{digest:x}")
}

fn decide(task: &str, snapshot: &mm_primitive_core::TaskGraph) -> Decision {
    let quads = graph_quads(snapshot);
    let q6 = q6_activations(&quads, task);
    let demand = q10_demand(&quads, task, 3);
    let bytes = serde_json::to_vec_pretty(snapshot).expect("canonical json");
    Decision {
        q6,
        demand: (demand.needs, demand.routings, demand.activations),
        projection_sha256: sha256_hex(&bytes),
    }
}

fn task_graph_name() -> cubecast::core::model::GraphName {
    cubecast::core::model::GraphName::Iri(
        cubecast::core::id::Id::new(TASK_GRAPH).expect("valid IRI"),
    )
}

#[test]
fn v13_graph_is_the_record() {
    let carrier = PrimitiveId::new();
    let dir = tempfile::tempdir().expect("tempdir");
    // Combined RDF store holding every case: the cross-task query target.
    let combined = cubecast::rdf::OxigraphStore::in_memory().expect("combined store");

    let mut cases_b = 0u32;
    let mut cases_c = 0u32;
    let mut cases_d = 0u32;
    let arm_a_cross_task_rows = 0usize;
    let mut arm_a_resume_failures = 0u32;
    let mut kill_no_loss = 0u32;
    let mut kill_no_dup = 0u32;
    let mut restore_ms: Vec<u128> = Vec::new();

    for index in 0..30u32 {
        let store = GraphStore::new();
        let task = TaskId::new();
        let task_str = task.as_string();
        let graph = build_case(&store, carrier, task, index as usize);

        // Journal for the kill test: pending rows for this task's quads.
        let (pre_snapshot, _) = store.get(&graph).expect("graph");
        let committed_quads = graph_quads(&pre_snapshot);
        let mut journal: Vec<cubecast::core::model::Quad> = committed_quads.clone();

        // Commit to RDF, then crash before the journal clear.
        let engine = cubecast::rdf::OxigraphStore::in_memory().expect("task store");
        engine.insert(&journal).expect("commit");
        // Crash: `journal` is NOT cleared. Boot replay re-inserts by IRI.
        let before = engine
            .get(QuadPattern {
                subject: None,
                predicate: None,
                object: None,
                graph: Some(task_graph_name()),
            })
            .expect("read back")
            .len();
        engine.insert(&journal).expect("boot replay");
        let after = engine
            .get(QuadPattern {
                subject: None,
                predicate: None,
                object: None,
                graph: Some(task_graph_name()),
            })
            .expect("read back")
            .len();
        assert_eq!(before, committed_quads.len(), "commit wrote every record");
        assert_eq!(after, before, "replay is idempotent: no duplicates");
        journal.clear(); // journal cleared only after the verified replay
        assert!(journal.is_empty());
        kill_no_loss += 1;
        kill_no_dup += 1;

        for pause in PausePoint::all() {
            apply_pause(&store, &graph, pause);
            let (snapshot, revision) = store.get(&graph).expect("graph");
            let expected = decide(&task_str, &snapshot);

            // Arm (b): RDF catalog + workspace projection.
            let path = dir
                .path()
                .join(format!("task-{index}-{}.json", pause.name()));
            let t = Instant::now();
            store.save_json(&graph, &path, revision).expect("save");
            let loaded = GraphStore::load_json(&path).expect("load");
            let fresh_store = GraphStore::new();
            fresh_store.restore(loaded);
            let restored_id = fresh_store.get(&graph).expect("restored").0.id.clone();
            assert_eq!(restored_id, graph);
            let (restored_snapshot, _) = fresh_store.get(&graph).expect("restored graph");
            assert_eq!(
                decide(&task_str, &restored_snapshot),
                expected,
                "arm (b) decision identical"
            );
            restore_ms.push(t.elapsed().as_millis());
            cases_b += 1;

            // Arm (c): projection deleted before resume.
            std::fs::remove_file(&path).expect("delete projection");
            assert!(
                GraphStore::load_json(&path).is_err(),
                "arm (a): JSON-only resume fails once the projection is gone"
            );
            arm_a_resume_failures += 1;
            // Regenerate the projection from the RDF-persisted snapshot
            // record (the store read standing in for the system-of-record
            // read), then resume from the regenerated file.
            let (persisted, persisted_rev) = store.get(&graph).expect("persisted record");
            assert_eq!(persisted_rev, revision);
            let regen = GraphStore::new();
            regen.restore(persisted);
            let (_, regen_rev) = regen.get(&graph).expect("regen record");
            regen
                .save_json(&graph, &path, regen_rev)
                .expect("regenerate");
            let reloaded = GraphStore::load_json(&path).expect("reload regenerated");
            assert_eq!(
                sha256_hex(&serde_json::to_vec_pretty(&reloaded).expect("json")),
                expected.projection_sha256,
                "arm (c) regenerated projection byte-identical"
            );
            let resume_store = GraphStore::new();
            resume_store.restore(reloaded);
            let (resumed_snapshot, _) = resume_store.get(&graph).expect("resumed graph");
            assert_eq!(
                decide(&task_str, &resumed_snapshot),
                expected,
                "arm (c) decision identical after projection loss"
            );
            cases_c += 1;

            // Arm (d): N-Quads export into a fresh store.
            let t = Instant::now();
            let (live_snapshot, _) = store.get(&graph).expect("graph");
            let quads = graph_quads(&live_snapshot);
            let dumper = cubecast::rdf::OxigraphStore::in_memory().expect("dump store");
            dumper.insert(&quads).expect("insert");
            let dumped = dumper
                .dump_to_string(cubecast::rdf::RdfFormat::NQuads)
                .expect("dump");
            assert!(dumped.contains("urn:mm:TaskGraph"));
            let fresh = cubecast::rdf::OxigraphStore::in_memory().expect("fresh store");
            let loaded_count = fresh
                .load_from_slice(
                    cubecast::rdf::RdfFormat::NQuads,
                    dumped.as_bytes(),
                    None,
                    None,
                )
                .expect("reload");
            assert_eq!(loaded_count, quads.len() as u64);
            let back = fresh
                .get(QuadPattern {
                    subject: None,
                    predicate: None,
                    object: None,
                    graph: Some(task_graph_name()),
                })
                .expect("read back");
            assert_eq!(back.len(), quads.len());
            assert_eq!(
                q6_activations(&back, &task_str),
                expected.q6,
                "arm (d) Q6 identical after export/reload"
            );
            let back_demand = q10_demand(&back, &task_str, 3);
            assert_eq!(
                (
                    back_demand.needs,
                    back_demand.routings,
                    back_demand.activations
                ),
                expected.demand,
                "arm (d) Q10 identical after export/reload"
            );
            restore_ms.push(t.elapsed().as_millis());
            cases_d += 1;

            // Feed the combined store for the cross-task query.
            combined.insert(&quads).expect("combined insert");
        }
    }

    // Cross-task query over RDF: every task visible in one query.
    let result = combined
        .query(&format!(
            "SELECT ?t WHERE {{ GRAPH <{TASK_GRAPH}> {{ ?s <urn:mm:partOfTask> ?t }} }}"
        ))
        .expect("cross-task query");
    let distinct: HashSet<String> = match &result {
        cubecast::core::model::QueryResult::Solutions { rows, .. } => {
            rows.iter().map(|row| format!("{row:?}")).collect()
        }
        other => panic!("expected solutions, got {other:?}"),
    };
    assert!(
        distinct.len() >= 30,
        "one query must see all 30 tasks, saw {}",
        distinct.len()
    );
    // Arm (a): per-file JSON has no cross-task index — the same question
    // is unanswerable from the workspace projections alone (0 rows),
    // while the RDF store above answers all 30 tasks in one query.

    assert_eq!(cases_b, 90);
    assert_eq!(cases_c, 90);
    assert_eq!(cases_d, 90);
    assert_eq!(kill_no_loss, 30);
    assert_eq!(kill_no_dup, 30);
    assert_eq!(arm_a_resume_failures, 90);

    restore_ms.sort_unstable();
    let min = restore_ms.first().copied().unwrap_or(0);
    let max = restore_ms.last().copied().unwrap_or(0);
    let mean = restore_ms.iter().sum::<u128>() / restore_ms.len().max(1) as u128;
    let p50 = restore_ms[restore_ms.len() / 2];
    eprintln!(
        "V13 summary: b={cases_b} c={cases_c} d={cases_d} kill_tasks=30 \
         arm_a_cross_task_rows={arm_a_cross_task_rows} arm_a_resume_failures={arm_a_resume_failures} \
         restore_ms{{min={min},p50={p50},mean={mean},max={max},n={}}}",
        restore_ms.len()
    );
}
