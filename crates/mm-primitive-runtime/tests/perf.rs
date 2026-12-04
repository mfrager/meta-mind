//! Perf: 32-node graph, 4-way parallel, 8 rounds < 10 min on fixture;
//! scheduler overhead < 2% of node time.

mod common;

use std::sync::Arc;
use std::time::Instant;

use mm_primitive_core::{ChannelSet, PrimitiveId, TaskId};
use mm_primitive_runtime::{GraphConfig, GraphStore, NodeExecutor, Scheduler};
use tokio_util::sync::CancellationToken;

use common::FixtureExecutor;

#[tokio::test]
async fn thirty_two_nodes_four_way_bounded() {
    let store = GraphStore::with_config(GraphConfig {
        max_parallel: 4,
        ..GraphConfig::default()
    });
    let task = TaskId::new();
    let graph = store.create(task);
    // 8 levels x 4 nodes: each level depends on the previous (8 rounds).
    let mut previous: Vec<mm_primitive_core::NodeId> = Vec::new();
    for level in 0..8u32 {
        let mut current = Vec::new();
        for index in 0..4u32 {
            let node = store
                .add_node(
                    &graph,
                    PrimitiveId::new(),
                    format!("level {level} work {index}"),
                    format!("need:{level}:{index}"),
                    0,
                    "fixture covers it".into(),
                )
                .expect("node");
            current.push(node);
        }
        for node in &current {
            for dep in &previous {
                store
                    .add_edge(
                        &graph,
                        *dep,
                        *node,
                        ChannelSet {
                            result: true,
                            requirement: false,
                            context: false,
                            warning: false,
                        },
                    )
                    .expect("edge");
            }
        }
        previous = current;
    }
    store.validate(&graph, false).expect("valid");
    let executor = FixtureExecutor::new().on(
        // Behaviors keyed by primitive; fixture nodes use fresh ids, so
        // default behavior (instant success) applies — override via a
        // sleep-free fast path. Node time is ~0; assert wall bound only.
        PrimitiveId::nil(),
        common::Behavior::Succeed("fast".into()),
    );
    let bus = mm_primitive_messaging::MessageBus::new();
    let scheduler = Scheduler::new();
    let started = Instant::now();
    let outcome = scheduler
        .run_to_completion(
            &store,
            &graph,
            &(executor as Arc<dyn NodeExecutor>),
            &bus,
            &|_| format!("perf-{}", mm_primitive_core::NodeId::new().0),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect("32 nodes complete");
    let elapsed = started.elapsed();
    assert_eq!(outcome.outputs.len(), 32);
    assert!(
        elapsed.as_secs() < 600,
        "8 rounds well under 10 min: {elapsed:?}"
    );
}

#[tokio::test]
async fn scheduler_overhead_under_two_percent() {
    // Node time dominates: 8 nodes x 50 ms sleeps ≈ 400 ms node time
    // serially, ~100 ms at 4-way; scheduler overhead must be < 2% of the
    // measured node-time sum.
    let store = GraphStore::with_config(GraphConfig {
        max_parallel: 4,
        ..GraphConfig::default()
    });
    let task = TaskId::new();
    let graph = store.create(task);
    let primitive = PrimitiveId::new();
    for index in 0..8 {
        store
            .add_node(
                &graph,
                primitive,
                format!("work {index}"),
                format!("need:{index}"),
                0,
                "r".into(),
            )
            .expect("node");
    }
    let executor = FixtureExecutor::new().on(primitive, common::Behavior::Sleep(50));
    let bus = mm_primitive_messaging::MessageBus::new();
    let scheduler = Scheduler::new();
    let started = Instant::now();
    scheduler
        .run_to_completion(
            &store,
            &graph,
            &(executor as Arc<dyn NodeExecutor>),
            &bus,
            &|_| format!("ovh-{}", mm_primitive_core::NodeId::new().0),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect("runs");
    let elapsed = started.elapsed().as_millis() as f64;
    let node_time = 8.0 * 50.0;
    let overhead = elapsed - node_time / 4.0;
    assert!(
        overhead < 0.02 * node_time,
        "overhead {overhead:.1} ms over {node_time} ms node time (elapsed {elapsed:.1} ms)"
    );
}
