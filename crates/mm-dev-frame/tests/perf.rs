//! Perf: 200-file index < 5 s; 12-component round < 3 min on fixture.

mod common;

use std::sync::Arc;
use std::time::Instant;

use mm_primitive_core::{NodeId, PrimitiveId, TaskId};
use mm_primitive_runtime::{GraphStore, NodeExecutor, Scheduler};
use tokio_util::sync::CancellationToken;

#[test]
fn index_two_hundred_files_fast() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join("src")).expect("mkdir");
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"big\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("manifest");
    std::fs::write(root.join("src").join("lib.rs"), "pub mod a;\n").expect("lib");
    for index in 0..200 {
        let prev = if index == 0 {
            "crate::types::UserId".to_string()
        } else {
            format!("crate::m{:03}::Thing", index - 1)
        };
        std::fs::write(
            root.join("src").join(format!("m{index:03}.rs")),
            format!("use {prev};\n\npub struct Thing;\n\npub fn f() {{}}\n"),
        )
        .expect("write");
    }
    std::fs::write(
        root.join("src").join("types.rs"),
        "pub type UserId = u64;\n",
    )
    .expect("types");
    let started = Instant::now();
    let index = mm_dev_frame::RepositoryIndex::build(&root).expect("index");
    let elapsed = started.elapsed();
    assert!(index.components.len() >= 200, "{}", index.components.len());
    assert!(elapsed.as_secs() < 5, "200-file index: {elapsed:?}");
}

#[tokio::test]
async fn twelve_component_round_fast() {
    let store = GraphStore::new();
    let bus = mm_primitive_messaging::MessageBus::new();
    let task = TaskId::new();
    let graph = store.create(task);
    for index in 0..12 {
        let node: NodeId = store
            .add_node(
                &graph,
                PrimitiveId::new(),
                format!("work {index}"),
                format!("need:{index}"),
                0,
                "covers it".into(),
            )
            .expect("node");
        let _ = node;
    }
    struct InstantExec;
    #[async_trait::async_trait]
    impl NodeExecutor for InstantExec {
        async fn execute(
            &self,
            activation: &mm_primitive_core::Activation,
            _ctx: mm_primitive_runtime::NodeContext,
        ) -> mm_primitive_core::PrimitiveOutput {
            mm_primitive_core::PrimitiveOutput {
                result: mm_primitive_core::ResultEnvelope::Success,
                summary: Some("ok".into()),
                messages: vec![],
                artifacts: vec![],
                evidence: vec![],
                usage: Default::default(),
                session: None,
                producer: activation.primitive,
                evidence_records: vec![],
                requested_timeout_ms: None,
            }
        }
    }
    let scheduler = Scheduler::new();
    let started = Instant::now();
    let outcome = scheduler
        .run_to_completion(
            &store,
            &graph,
            &(Arc::new(InstantExec) as Arc<dyn NodeExecutor>),
            &bus,
            &|_| "perf".to_string(),
            Default::default(),
            CancellationToken::new(),
        )
        .await
        .expect("runs");
    let elapsed = started.elapsed();
    assert_eq!(outcome.outputs.len(), 12);
    assert!(elapsed.as_secs() < 180, "12-component round: {elapsed:?}");
}
