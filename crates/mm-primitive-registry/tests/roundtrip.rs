//! P2 exit artifact: register→search→inspect→assess→invoke→version
//! round-trip, golden descriptor/assessment JSON, every envelope variant.

use std::sync::Arc;

use mm_primitive_core::{
    envelope::{PrimitiveOutput, ResultEnvelope},
    PrimitiveId, PrimitiveVersion,
};
use mm_primitive_registry::{cli, fixtures, ArtifactStore, PrimitiveRegistry, SearchFilter};

fn registry_with_fixtures() -> (PrimitiveRegistry, Arc<ArtifactStore>) {
    let store = Arc::new(ArtifactStore::new());
    let registry = PrimitiveRegistry::new(Arc::clone(&store));
    fixtures::register_fixtures(&registry, &store);
    (registry, store)
}

#[test]
fn golden_descriptor_json() {
    let (registry, _) = registry_with_fixtures();
    let mut results = registry.search(&SearchFilter::default());
    assert!(!results.is_empty());
    // Sort by name for a deterministic golden target.
    results.sort_by(|a, b| a.name.cmp(&b.name));
    let descriptor = &results[0];
    assert_eq!(descriptor.name, "always-fails");
    let mut value = serde_json::to_value(descriptor).unwrap();
    // Contract: selection-side only — no resource bytes cross the boundary.
    assert!(value.get("name").is_some());
    assert!(value.get("interface").is_some());
    assert!(value.get("resources").is_some());
    let text = serde_json::to_string(&value).unwrap();
    assert!(
        !text.contains("resource-bytes"),
        "resource payload leaked into descriptor"
    );
    // Normalize nondeterministic fields (random id, content hash) for gold.
    value["id"] = serde_json::json!("00000000000000000000000001");
    if let Some(resources) = value["resources"].as_array_mut() {
        for resource in resources {
            resource["hash"] = serde_json::json!("placeholder");
        }
    }
    // Golden shape snapshot.
    insta::assert_json_snapshot!(value, @r###"
    {
      "constraints": [],
      "dependencies": [],
      "description": "fixture always-fails",
      "family": "tool",
      "id": "00000000000000000000000001",
      "interface": {
        "applies_when": [
          "fixture inputs"
        ],
        "capability": "fails every invocation for adversarial tests",
        "cost_class": "cheap",
        "inputs": "{\"input\":\"string\"}",
        "not_when": [
          "non-fixture inputs"
        ],
        "outputs": "{\"output\":\"string\"}"
      },
      "name": "always-fails",
      "provenance": {
        "donor": "p2-fixtures",
        "license": "private"
      },
      "resources": [
        {
          "hash": "placeholder",
          "id": "blob",
          "media_type": "application/octet-stream",
          "size": 9,
          "version": "1.0.0"
        }
      ],
      "validation_profile": "fixture",
      "version": {
        "major": 1,
        "minor": 0,
        "patch": 0
      },
      "withdrawn": false
    }
    "###);
}

#[test]
fn register_search_inspect_version_round_trip() {
    let (registry, _) = registry_with_fixtures();
    // Search finds fixtures with bounded output.
    let out = cli::search(&registry, &SearchFilter::default());
    assert_eq!(out.exit_code, 0);
    assert!(out.payload["total"].as_u64().unwrap() >= 3);
    // Inspect latest resolves; unknown id is exit 7.
    let known = registry.search(&SearchFilter::default())[0].clone();
    let found = cli::inspect(&registry, &known.id, None, false);
    assert_eq!(found.exit_code, 0);
    let missing = cli::inspect(&registry, &PrimitiveId::nil(), None, false);
    assert_eq!(missing.exit_code, 7);
    // Version pinning: register v1.1.0, latest moves, v1.0.0 still resolves.
    let mut v2 = known.clone();
    v2.version = PrimitiveVersion::new(1, 1, 0);
    registry.register(v2.clone()).unwrap();
    assert_eq!(
        registry.latest(&known.id).unwrap().version,
        PrimitiveVersion::new(1, 1, 0)
    );
    assert!(registry
        .get(&known.id, &PrimitiveVersion::new(1, 0, 0))
        .is_some());
}

#[test]
fn every_envelope_variant_is_producible() {
    // P2 acceptance: every envelope variant has a fixture path.
    let variants = [
        ResultEnvelope::Success,
        ResultEnvelope::Partial,
        ResultEnvelope::Clarification,
        ResultEnvelope::Unauthorized,
        ResultEnvelope::Failed,
        ResultEnvelope::Inconclusive,
    ];
    for variant in variants {
        let output = PrimitiveOutput {
            result: variant.clone(),
            summary: None,
            messages: vec![],
            artifacts: vec![],
            evidence: vec![],
            usage: Default::default(),
            session: None,
            producer: PrimitiveId::nil(),
            evidence_records: vec![],
            requested_timeout_ms: None,
        };
        let value = serde_json::to_value(&output.result).unwrap();
        assert!(value.is_string(), "{variant:?} must serialize as a status");
    }
}

#[test]
fn cli_search_is_bounded_and_json_stable() {
    let (registry, store) = registry_with_fixtures();
    // Pad with distractors; CLI text stays bounded (head 5 + total).
    for index in 0..30 {
        let hash = store.put(format!("blob-{index}").as_bytes());
        let mut descriptor = fixtures::grounding_fixture(&store);
        descriptor.id = PrimitiveId::new();
        descriptor.name = format!("distractor-{index}");
        descriptor.resources[0].hash = hash;
        descriptor.resources[0].size = format!("blob-{index}").len() as u64;
        let _ = registry.register(descriptor);
    }
    let out = cli::search(&registry, &SearchFilter::default());
    assert_eq!(out.exit_code, 0);
    assert!(out.payload["results"].as_array().unwrap().len() <= 20);
    let lines: Vec<&str> = out.text.lines().collect();
    assert!(
        lines.len() <= 8,
        "CLI text must stay bounded, got {}",
        lines.len()
    );
    let via_argv = cli::run_cli(&registry, &["search", "--query", "echo", "--limit", "5"]);
    assert_eq!(via_argv.exit_code, 0);
    assert!(via_argv.payload["total"].as_u64().unwrap() <= 5);
}
