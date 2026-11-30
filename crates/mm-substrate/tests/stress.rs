//! Phase 8 reliability: concurrent dispatch stress.
//!
//! N concurrent `invoke` + `context` dispatches through one shared
//! `ToolRouter` must all succeed with exactly one journal row each — no
//! deadlock, no lost rows. (Native-module quiesce under load is covered
//! by the busy-path tests in `mm-serve/tests/plugins.rs`.)

use std::sync::Arc;

use mm_agentstream::EventType;
use mm_substrate::{CallCtx, MockBackend, ToolRouter};

fn backend() -> Arc<dyn mm_substrate::ModuleBackend> {
    Arc::new(MockBackend::new().on("memory.store", "memory", |input| {
        Ok(serde_json::json!({"stored": true, "input": input}))
    }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_dispatch_all_succeed_and_journal() {
    const N: usize = 100;
    let graph = Arc::new(mm_graph::GraphEngine::in_memory().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(mm_agentstream::EventStore::new(dir.path()).unwrap());
    store.ensure_session("s", "u", None).unwrap();
    let client: Arc<dyn mm_llm::LlmClient> = Arc::new(mm_llm::MockClient::script(vec![]));
    let router = Arc::new(ToolRouter::new(
        Arc::clone(&graph),
        Arc::clone(&store),
        client,
        backend(),
        "Test Being",
        "Test User",
        65536,
        12,
    ));

    let mut handles = Vec::with_capacity(2 * N);
    for i in 0..N {
        let invoke_router = Arc::clone(&router);
        handles.push(tokio::spawn(async move {
            invoke_router
                .execute(
                    "invoke",
                    &serde_json::json!({"capability": "memory.store", "input": {"n": i}}),
                    &CallCtx::test("s", &format!("invoke-{i}")),
                )
                .await
        }));
        let ctx_router = Arc::clone(&router);
        handles.push(tokio::spawn(async move {
            ctx_router
                .execute(
                    "context",
                    &serde_json::json!({"area": "memory", "operation": "recall", "input": {"purpose": "load"}}),
                    &CallCtx::test("s", &format!("ctx-{i}")),
                )
                .await
        }));
    }
    for handle in handles {
        let result = handle.await.unwrap();
        assert!(result.ok, "{:?}", result.error);
    }

    let actions: Vec<_> = store
        .events("s", 1, None)
        .unwrap()
        .into_iter()
        .filter(|event| event.event_type == EventType::InternalAction)
        .collect();
    assert_eq!(actions.len(), 2 * N);
}
