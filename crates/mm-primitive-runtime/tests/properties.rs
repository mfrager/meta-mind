//! Properties: generated DAGs never schedule before data deps; accepted
//! graphs terminate within `max_rounds`; edits replay idempotently.

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use mm_primitive_core::{ChannelSet, PrimitiveId, TaskId};
use mm_primitive_runtime::{GraphConfig, GraphStore, NodeExecutor};
use proptest::prelude::*;
use tokio_util::sync::CancellationToken;

use common::FixtureExecutor;

fn data() -> ChannelSet {
    ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    }
}

/// Random DAG as an edge list over `n` nodes (edges only i -> j, i < j).
fn dag_strategy() -> impl Strategy<Value = (usize, Vec<(usize, usize)>)> {
    (
        2usize..8,
        prop::collection::vec((0usize..8, 0usize..8), 0..12),
    )
        .prop_map(|(n, pairs)| {
            let mut edges = HashSet::new();
            for (a, b) in pairs {
                let (a, b) = (a % n, b % n);
                if a != b {
                    edges.insert((a.min(b), a.max(b)));
                }
            }
            (n, edges.into_iter().collect())
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn generated_dags_schedule_after_deps((n, edges) in dag_strategy()) {
        let store = GraphStore::new();
        let task = TaskId::new();
        let graph = store.create(task);
        let mut nodes = Vec::new();
        for index in 0..n {
            nodes.push(
                store.add_node(
                    &graph, PrimitiveId::new(),
                    format!("work {index}"), format!("need:{index}"), 0, "r".into(),
                ).expect("node"),
            );
        }
        for (a, b) in &edges {
            store.add_edge(&graph, nodes[*a], nodes[*b], data()).expect("edge");
        }
        let report = store.validate(&graph, false).expect("generated DAG valid");
        // Every edge goes from an earlier-or-equal round to a later round.
        let mut round_of: HashMap<String, usize> = HashMap::new();
        for (round, ids) in report.plan.iter().enumerate() {
            for id in ids {
                round_of.insert(id.clone(), round);
            }
        }
        prop_assert_eq!(round_of.len(), n, "every node scheduled exactly once");
        for (a, b) in &edges {
            let ra = round_of[&nodes[*a].0.to_string()];
            let rb = round_of[&nodes[*b].0.to_string()];
            prop_assert!(ra < rb, "edge {} -> {} scheduled in rounds {ra} -> {rb}", nodes[*a].0, nodes[*b].0);
        }
    }

    #[test]
    fn accepted_graphs_terminate_within_max_rounds((n, edges) in dag_strategy()) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        let store = GraphStore::with_config(GraphConfig { max_parallel: 4, ..GraphConfig::default() });
        let task = TaskId::new();
        let graph = store.create(task);
        let mut nodes = Vec::new();
        for index in 0..n {
            nodes.push(
                store.add_node(
                    &graph, PrimitiveId::new(),
                    format!("work {index}"), format!("need:{index}"), 0, "r".into(),
                ).expect("node"),
            );
        }
        for (a, b) in &edges {
            store.add_edge(&graph, nodes[*a], nodes[*b], data()).expect("edge");
        }
        let depth = longest_path(n, &edges);
        let max_rounds = store.config().max_rounds;
        prop_assert!((depth as u32) < max_rounds, "fixture depth {depth} fits the bound");
        let max_rounds_seen = runtime.block_on(async {
            let bus = mm_primitive_messaging::MessageBus::new();
            let scheduler = mm_primitive_runtime::Scheduler::new();
            let executor = FixtureExecutor::new();
            scheduler.run_to_completion(
                &store, &graph,
                &(executor as Arc<dyn NodeExecutor>),
                &bus, &|_| "prop".to_string(), Default::default(), CancellationToken::new(),
            ).await.expect("terminates").rounds
        });
        prop_assert!(max_rounds_seen <= max_rounds, "terminated within max_rounds");
    }
}

fn longest_path(n: usize, edges: &[(usize, usize)]) -> usize {
    let mut depth = vec![0usize; n];
    let mut sorted = edges.to_vec();
    sorted.sort();
    for (a, b) in sorted {
        depth[b] = depth[b].max(depth[a] + 1);
    }
    depth.into_iter().max().unwrap_or(0)
}

#[test]
fn edits_replay_idempotently() {
    // Applying the same edit script to two identical restores yields
    // identical decisions (deterministic replay, §2.10).
    let store = GraphStore::new();
    let task = TaskId::new();
    let first = store.create(task);
    let second = store.create(task);
    for graph in [&first, &second] {
        let node = store
            .add_node(
                graph,
                PrimitiveId::new(),
                "work".into(),
                "need:w".into(),
                0,
                "r".into(),
            )
            .expect("node");
        store
            .set_request(graph, node, "work revised".into())
            .expect("edit");
    }
    let (a, _) = store.get(&first).expect("first");
    let (b, _) = store.get(&second).expect("second");
    assert_eq!(a.nodes.len(), b.nodes.len());
    let requests_a: Vec<_> = {
        let mut requests: Vec<_> = a
            .nodes
            .values()
            .map(|activation| activation.request.clone())
            .collect();
        requests.sort();
        requests
    };
    let requests_b: Vec<_> = {
        let mut requests: Vec<_> = b
            .nodes
            .values()
            .map(|activation| activation.request.clone())
            .collect();
        requests.sort();
        requests
    };
    assert_eq!(requests_a, requests_b, "replayed edits agree");
}
