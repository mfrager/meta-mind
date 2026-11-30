//! Phase 8 benches: seed, scoped read, fragment assemble, topic tail read.
//!
//! Baselines (2026-11-30, in-memory store, dev machine) are recorded in
//! `infodocs/graph-and-plugins.md`. Run with `cargo bench -p mm-graph`.

use criterion::{criterion_group, criterion_main, Criterion};
use mm_graph::{names, rdf_xml, BeingSeed, GraphEngine};

fn seeded_engine() -> GraphEngine {
    let engine = GraphEngine::in_memory().unwrap();
    engine.seed(&seed()).unwrap();
    engine
        .set_topic_label(Some("Bench topic label here"))
        .unwrap();
    engine
}

fn seed() -> BeingSeed {
    BeingSeed::new("Bench Being", "Bench User", "primary-user").unwrap()
}

fn fragment_input() -> rdf_xml::FragmentInput {
    rdf_xml::FragmentInput {
        being_name: "Bench Being".into(),
        user_name: "Bench User".into(),
        topic: Some("Bench topic label here".into()),
        purpose: "Store a relevant architectural decision".into(),
        memory_type: Some("episodic".into()),
    }
}

fn bench_seed(criterion: &mut Criterion) {
    criterion.bench_function("seed", |bencher| {
        bencher.iter(|| {
            let engine = GraphEngine::in_memory().unwrap();
            engine.seed(&seed()).unwrap();
        });
    });
}

fn bench_scoped_read(criterion: &mut Criterion) {
    let engine = seeded_engine();
    criterion.bench_function("scoped_read_identity", |bencher| {
        bencher.iter(|| engine.read_graph(names::graphs::IDENTITY).unwrap());
    });
}

fn bench_fragment_assemble(criterion: &mut Criterion) {
    let input = fragment_input();
    criterion.bench_function("fragment_assemble", |bencher| {
        bencher.iter(|| rdf_xml::to_rdf_xml(&input, 65536).unwrap());
    });
}

fn bench_topic_tail_read(criterion: &mut Criterion) {
    let engine = seeded_engine();
    criterion.bench_function("topic_label_read", |bencher| {
        bencher.iter(|| engine.topic_label().unwrap());
    });
}

criterion_group!(
    benches,
    bench_seed,
    bench_scoped_read,
    bench_fragment_assemble,
    bench_topic_tail_read
);
criterion_main!(benches);
