//! Phase 8 reliability: persistent store survives a restart.
//!
//! Seed → drop the engine → reopen the same directory → the Being seed
//! is intact. This is the premise the operator backup/restore procedure
//! rests on (stop the server, copy `<data_dir>`, restart).

use mm_graph::{names, BeingSeed, GraphEngine};

fn seed() -> BeingSeed {
    BeingSeed::new("Test Being", "Test User", "primary-user").unwrap()
}

#[test]
fn persistent_store_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graph");
    let before: Vec<String> = {
        let engine = GraphEngine::open(&path).unwrap();
        engine.seed(&seed()).unwrap();
        assert!(engine.is_seeded());
        engine
            .read_graph(names::graphs::IDENTITY)
            .unwrap()
            .iter()
            .map(|quad| format!("{} {} {}", quad.subject, quad.predicate, quad.object))
            .collect()
    };
    assert!(!before.is_empty());
    // Reopen the same directory: same quads, no reseed needed.
    let engine = GraphEngine::open(&path).unwrap();
    assert!(engine.is_seeded());
    let after: Vec<String> = engine
        .read_graph(names::graphs::IDENTITY)
        .unwrap()
        .iter()
        .map(|quad| format!("{} {} {}", quad.subject, quad.predicate, quad.object))
        .collect();
    assert_eq!(before, after);
}
