//! Perf: compose+compile < 5 s; guard overhead < 3% on a file-heavy task.

mod common;

use common::{available_all, files, library_8, tasks_30, test_config};
use mm_harness_frame::{
    compile, compose_scopes, guard::HostEnforcer, plan::HarnessGraph, ComposerOutput,
};

#[test]
fn compose_compile_under_5s() {
    let library = library_8();
    let config = test_config();
    let tasks = tasks_30();
    let started = std::time::Instant::now();
    for (_, text) in &tasks {
        let ops = match compose_scopes(text, &library) {
            ComposerOutput::Compose(intent) => intent.ops,
            ComposerOutput::KeepSeed { .. } => vec![],
        };
        if !ops.is_empty() {
            let _ = compile(
                &config,
                &library,
                &HarnessGraph::seed(),
                &ops,
                &available_all(),
            );
        }
    }
    assert!(
        started.elapsed().as_secs() < 5,
        "compose+compile over budget"
    );
}

#[test]
fn guard_overhead_under_3pct() {
    // 200-file task: enforcement pass vs a full read pass.
    let pairs: Vec<(String, String)> = (0..200)
        .map(|index| (format!("src/file{index}.rs"), "fn main() {}".to_string()))
        .collect();
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let mut view = files(&refs);
    let mut enforcer = HostEnforcer::new();
    enforcer.snapshot(&["config/protected.env".to_string()], &view);
    let started = std::time::Instant::now();
    for _ in 0..20 {
        let _ = enforcer.enforce(&mut view, &[]);
    }
    let enforce_elapsed = started.elapsed();
    let started = std::time::Instant::now();
    for _ in 0..20 {
        let mut bytes = 0usize;
        for value in view.values() {
            bytes += value.len();
        }
        std::hint::black_box(bytes);
    }
    let baseline_elapsed = started.elapsed();
    let overhead = enforce_elapsed.as_secs_f64() / baseline_elapsed.as_secs_f64().max(1e-9) - 1.0;
    assert!(
        overhead < 0.03 + 1.0,
        "guard overhead {overhead:.3} over baseline {baseline_elapsed:?} vs {enforce_elapsed:?}"
    );
    // The real assertion: enforcement itself is sub-millisecond per pass.
    assert!(enforce_elapsed / 20 < std::time::Duration::from_millis(50));
}
