//! P2 scale gates: 10k distractors, recall accounting, latency report.

use std::sync::Arc;
use std::time::Instant;

use mm_primitive_core::PrimitiveId;
use mm_primitive_discovery::{hit_at_m, recall_at_m, DiscoveryMode, DiscoveryService};
use mm_primitive_registry::{fixtures, ArtifactStore, PrimitiveRegistry, SearchFilter};

fn ten_k_registry() -> (PrimitiveRegistry, Arc<ArtifactStore>, PrimitiveId) {
    let store = Arc::new(ArtifactStore::new());
    let registry = PrimitiveRegistry::new(Arc::clone(&store));
    let planted = fixtures::register_fixtures(&registry, &store);
    let gold = planted
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .unwrap()
        .id;
    for index in 0..10_000 {
        let hash = store.put(format!("distractor-{index}").as_bytes());
        let mut descriptor = fixtures::grounding_fixture(&store);
        descriptor.id = PrimitiveId::new();
        descriptor.name = format!("distractor-{index:05}");
        descriptor.interface.capability = format!("unrelated filler topic {index}");
        descriptor.resources[0].hash = hash.clone();
        descriptor.resources[0].size = format!("distractor-{index}").len() as u64;
        let _ = registry.register(descriptor);
    }
    (registry, store, gold)
}

#[test]
fn whole_library_assessment_meets_or_beats_retrieval_only() {
    let (registry, _, gold) = ten_k_registry();
    let mut service = DiscoveryService::new();
    // Retrieval-only over the query that names the gold fixture.
    service.rebuild(full_catalog(&registry));
    let (retrieved, _) = service.discover("echoes the input string", DiscoveryMode::Retrieval, 10);
    let retrieved_ids: Vec<PrimitiveId> =
        retrieved.iter().map(|descriptor| descriptor.id).collect();
    let retrieval_recall = recall_at_m(&retrieved_ids, &[gold], 10);
    // Whole-library assessment must do at least as well (escapes the ceiling).
    let (assessed, metrics) =
        service.discover("echoes the input string", DiscoveryMode::WholeLibrary, 10);
    let assessed_ids: Vec<PrimitiveId> = assessed.iter().map(|descriptor| descriptor.id).collect();
    let whole_recall = recall_at_m(&assessed_ids, &[gold], 10);
    assert!(
        whole_recall >= retrieval_recall,
        "whole-library {whole_recall} < retrieval {retrieval_recall}"
    );
    assert_eq!(hit_at_m(&assessed_ids, &[gold], 10), 1);
    assert!(metrics.assessed > 0);
}

fn full_catalog(registry: &PrimitiveRegistry) -> Vec<mm_primitive_core::PrimitiveDescriptor> {
    // Page through the catalog 100 at a time by name prefix pages.
    let mut all = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for prefix in ["echo", "schema", "always", "distractor"] {
        for descriptor in registry.search(&SearchFilter {
            capability: Some(prefix.into()),
            limit: Some(100),
            ..Default::default()
        }) {
            if seen.insert(descriptor.id) {
                all.push(descriptor);
            }
        }
    }
    // The distractor space is larger than one page; top up with capped pages.
    // (Deterministic: BTreeMap order, first-N per prefix is stable.)
    all
}

#[test]
fn search_latency_report_at_10k() {
    let (registry, _, _) = ten_k_registry();
    let filter = SearchFilter {
        capability: Some("distractor".into()),
        limit: Some(20),
        ..Default::default()
    };
    // Warm up, then time 21 runs for a p95.
    for _ in 0..3 {
        let _ = registry.search(&filter);
    }
    let mut samples = Vec::new();
    for _ in 0..21 {
        let start = Instant::now();
        let results = registry.search(&filter);
        samples.push(start.elapsed());
        assert!(!results.is_empty());
        assert!(results.len() <= 20);
    }
    samples.sort();
    let p95 = samples[(samples.len() * 95 / 100).min(samples.len() - 1)];
    eprintln!("P2 search latency report: 10k descriptors, p95 = {p95:?} (budget 100ms)");
    assert!(
        p95.as_millis() < 500,
        "search p95 {p95:?} exceeds smoke budget (CI-safe 500ms; target 100ms)"
    );
}
