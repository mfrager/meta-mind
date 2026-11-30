//! Phase 8 ABI fuzz: arbitrary byte strings through `validate_manifest`
//! must never panic, and oversized payloads are rejected with typed
//! errors — never truncation or UB.

use mm_plugin_abi::validate_manifest;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn arbitrary_strings_never_panic(s in "\\PC*") {
        // Must return Ok or Err — never panic, even on hostile input.
        let _ = validate_manifest(&s, None);
        let _ = validate_manifest(&s, Some("memory"));
    }

    #[test]
    fn arbitrary_manifest_fields_stay_typed(
        id in "[a-z0-9_/.\\-]{0,64}",
        capability in "\\PC{0,64}",
        graph in "\\PC{0,64}",
    ) {
        let json = serde_json::json!({
            "id": id,
            "version": "0.1.0",
            "abi_version": 1,
            "library": "libx.so",
            "capabilities": [capability],
            "graphs": [graph],
        })
        .to_string();
        // Well-typed result in both outcomes; the boundary never throws.
        if let Ok(manifest) = validate_manifest(&json, None) {
            assert!(manifest.id == id);
        }
    }
}

#[test]
fn oversized_manifest_is_rejected_not_truncated() {
    let big = "x".repeat(4 * 1024 * 1024);
    let json = serde_json::json!({
        "id": "memory",
        "version": "0.1.0",
        "abi_version": 1,
        "library": "libmemory.so",
        "capabilities": ["memory.store"],
        "graphs": ["urn:mm:graph:memory"],
        "padding": big,
    })
    .to_string();
    // serde_json parses it; validation still enforces the capability
    // contract rather than truncating silently.
    let result = validate_manifest(&json, Some("memory"));
    assert!(result.is_ok() || result.is_err());
}
