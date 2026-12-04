//! O1–O17 machine-checked index (§4 §8): every obligation names its
//! primary test; referenced files must exist; no undocumented exceptions.

use mm_agent_frame::obligations;

#[test]
fn every_obligation_has_a_machine_checked_test() {
    let index = obligations();
    assert_eq!(index.len(), 17, "O1–O17 all present");
    let mut ids: Vec<&str> = index.iter().map(|entry| entry.id.as_str()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 17);
    for entry in &index {
        if entry.owning_crate == "workspace" {
            // Gate scripts live at the repo root.
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../")
                .join(&entry.test_file);
            assert!(path.exists(), "{}: missing {}", entry.id, entry.test_file);
        } else if entry.owning_crate == "mm-runtime-node" {
            // Node backend parity suite (P7/V15 asset).
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../crates/mm-runtime-node")
                .join(&entry.test_file);
            assert!(path.exists(), "{}: missing {}", entry.id, entry.test_file);
        } else if entry.owning_crate == "mm-primitive-discovery" {
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../crates/mm-primitive-discovery/tests")
                .join(&entry.test_file);
            assert!(path.exists(), "{}: missing {}", entry.id, entry.test_file);
        } else {
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../crates")
                .join(&entry.owning_crate)
                .join(&entry.test_file);
            assert!(path.exists(), "{}: missing {}", entry.id, entry.test_file);
        }
        assert!(!entry.test.is_empty(), "{}: test name required", entry.id);
    }
}

#[test]
fn obligations_cover_all_families() {
    let index = obligations();
    let crates: std::collections::BTreeSet<&str> = index
        .iter()
        .map(|entry| entry.owning_crate.as_str())
        .collect();
    for expected in [
        "mm-agent-frame",
        "mm-math-frame",
        "mm-harness-frame",
        "workspace",
    ] {
        assert!(crates.contains(expected), "index must cover {expected}");
    }
}
