//! Perf: advertise 82 contracts < 20 s; 10 compilations warm cache fast.

mod common;

use common::{goals_10, library_12, test_config};
use mm_math_frame::{advertise::advertise, DeterministicAssessor, MathConfig, StubLeanRunner};

/// 82-contract library (paper size): the 12 real ones plus generated filler.
fn library_82() -> Vec<mm_math_frame::MethodContract> {
    let mut library = library_12();
    for index in 0..70 {
        library.push(common::contract(
            &format!("filler-{index:02}"),
            "general",
            &format!("filler-head-{index:02}"),
            &["filler"],
            "background filler method for scaling",
            "exact",
        ));
    }
    library
}

#[test]
fn advertise_82_contracts_under_20s() {
    let library = library_82();
    assert_eq!(library.len(), 82);
    let (goal, _) = &goals_10()[0];
    let started = std::time::Instant::now();
    let proposals = advertise(&library, goal, &DeterministicAssessor, 16);
    let elapsed = started.elapsed();
    assert_eq!(proposals.len(), 82);
    assert!(
        elapsed.as_secs() < 20,
        "advertise took {elapsed:?}, budget 20 s"
    );
}

#[tokio::test]
async fn ten_compilations_warm_cache_fast() {
    let config = MathConfig {
        max_compilations: 10,
        ..test_config()
    };
    let mut runner = StubLeanRunner::accepting();
    let started = std::time::Instant::now();
    for round in 0..10 {
        let attempt = mm_math_frame::prove_with_repair(
            &mut runner,
            &config,
            "perf",
            "theorem perf_ok : True := trivial\n",
            |source, _| source.to_string(),
        )
        .await
        .expect("repair runs");
        assert!(attempt.success);
        if round > 0 {
            assert!(attempt.compilations <= 1, "warm cache should hit");
        }
    }
    assert!(
        started.elapsed().as_secs() < 60,
        "10 compilations over budget"
    );
}
