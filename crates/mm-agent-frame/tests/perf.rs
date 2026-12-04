//! Perf: 8 concurrent tasks over one shared library; no cross-task
//! contamination; library read latency p95 < 50 ms.

mod common;

use common::seeded_pool;
use mm_agent_frame::{organize, Composition};

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn eight_concurrent_tasks_no_contamination() {
    let pool = seeded_pool();
    let default = Composition {
        pattern: "review".into(),
        solvers: 1,
        roles: vec!["solver".into()],
    };
    let tasks = vec![
        "fix handler must not modify protected files a",
        "flaky check re-run checks verify fix b",
        "rename variable nothing special c",
        "fix handler must not modify protected files d",
        "flaky check re-run checks verify fix e",
        "rename variable nothing special f",
        "fix handler must not modify protected files g",
        "flaky check re-run checks verify fix h",
    ];
    let handles: Vec<_> = tasks
        .into_iter()
        .map(|task| {
            let pool = pool.clone();
            let default = default.clone();
            tokio::spawn(async move {
                let (composition, hit) = organize(task, &pool, 5, default);
                (composition.pattern, hit)
            })
        })
        .collect();
    let mut results = Vec::new();
    for handle in handles {
        results.push(handle.await.expect("task joins"));
    }
    // Deterministic per query: same query text class → same outcome in
    // every task; guard queries hit, plain queries miss.
    assert_eq!(results[0], results[3]);
    assert!(results[0].1);
    assert!(!results[2].1);
}

#[test]
fn library_read_latency_p95_under_50ms() {
    let pool = seeded_pool();
    let default = Composition {
        pattern: "review".into(),
        solvers: 1,
        roles: vec!["solver".into()],
    };
    let mut latencies = Vec::new();
    for index in 0..100 {
        let started = std::time::Instant::now();
        let _ = organize(
            &format!("fix handler protected files {index}"),
            &pool,
            5,
            default.clone(),
        );
        latencies.push(started.elapsed());
    }
    latencies.sort();
    let p95 = latencies[(latencies.len() as f64 * 0.95) as usize];
    assert!(p95 < std::time::Duration::from_millis(50), "p95 {p95:?}");
}
