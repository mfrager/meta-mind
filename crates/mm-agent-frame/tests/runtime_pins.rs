//! Runtime plane (§14.17 P12): pins + lock recorded; session restore
//! drill with a fresh interpreter view; S12-adjacent sequencing.

use std::collections::{BTreeMap, BTreeSet};

use mm_agent_frame::{lock_environment, restore_matches, RuntimePin};

fn pins() -> RuntimePin {
    RuntimePin {
        backends: BTreeMap::from([
            ("python".into(), "cpython-pyo3 3.12".into()),
            ("node".into(), "node 22".into()),
        ]),
        shell: "bashkit 1.0.0".into(),
        registry: "frames r12".into(),
    }
}

fn workspace() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("task.json".into(), b"{}".to_vec()),
        ("graph.json".into(), b"{\"nodes\":[]}".to_vec()),
    ])
}

#[test]
fn restore_with_fresh_view_reproduces() {
    let lock = lock_environment(pins(), &workspace(), "graph-state-1");
    // Fresh interpreter, same files → same hash: restore reproduces.
    assert!(restore_matches(&lock, &workspace()));
    // Different files → mismatch detected, never silently accepted.
    let mut changed = workspace();
    changed.insert("graph.json".into(), b"{\"nodes\":[1]}".to_vec());
    assert!(!restore_matches(&lock, &changed));
}

#[test]
fn pins_recorded_for_reproducible_evaluation() {
    let lock = lock_environment(pins(), &workspace(), "graph-state-1");
    assert!(lock.pins.backends.contains_key("python"));
    assert!(lock.pins.backends.contains_key("node"));
    assert!(!lock.workspace_hash.is_empty() && !lock.graph_hash.is_empty());
    // One model-facing tool only: pins name backends, never new tools.
    assert!(!lock.pins.backends.contains_key("bash"));
}

#[test]
fn no_cross_session_interpreter_state() {
    // Two sessions over one registry: disjoint file views, disjoint locks.
    let mut first = workspace();
    first.insert("session".into(), b"a".to_vec());
    let mut second = workspace();
    second.insert("session".into(), b"b".to_vec());
    let first_lock = lock_environment(pins(), &first, "g");
    let second_lock = lock_environment(pins(), &second, "g");
    assert_ne!(first_lock.workspace_hash, second_lock.workspace_hash);
    assert!(!restore_matches(&first_lock, &second));
    let _ = BTreeSet::<String>::new();
}
