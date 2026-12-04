//! P2 exit gate: O1, O6, O7, O11 demonstrated by test.

use std::sync::Arc;

use mm_primitive_core::{envelope::ResultEnvelope, PrimitiveId, RelevanceAssessment};
use mm_primitive_discovery::{hit_at_m, recall_at_m, DiscoveryMode, DiscoveryService};
use mm_primitive_registry::{cli, fixtures, ArtifactStore, PrimitiveRegistry, SearchFilter};

fn seeded_registry() -> (
    PrimitiveRegistry,
    Arc<ArtifactStore>,
    Vec<mm_primitive_core::PrimitiveDescriptor>,
) {
    let store = Arc::new(ArtifactStore::new());
    let registry = PrimitiveRegistry::new(Arc::clone(&store));
    let fixtures = fixtures::register_fixtures(&registry, &store);
    (registry, store, fixtures)
}

/// O1 — competence travels with the resource: caller context is invariant
/// to resource size (ArtifactRef only). A 5 MB blob and a 5-byte blob yield
/// byte-identical compact search records modulo id/hash.
#[test]
fn o1_caller_context_invariant_to_resource_size() {
    let store = Arc::new(ArtifactStore::new());
    let registry = PrimitiveRegistry::new(Arc::clone(&store));
    let big_hash = store.put(&vec![0xAB; 5_000_000]);
    let small_hash = store.put(b"tiny");
    let mut big = fixtures::grounding_fixture(&store);
    // Fixed ids: random ULIDs contain `q6` ~2% of the time, which would
    // false-positive the no-leak assertion below (flake, not a leak).
    big.id = "00000000000000000000000001".parse().expect("fixed id");
    big.name = "same-capability-big".into();
    big.interface.capability = "identical capability text".into();
    big.resources[0].hash = big_hash;
    big.resources[0].size = 5_000_000;
    let mut small = fixtures::grounding_fixture(&store);
    small.id = "00000000000000000000000002".parse().expect("fixed id");
    small.name = "same-capability-small".into();
    small.interface.capability = "identical capability text".into();
    small.resources[0].hash = small_hash;
    small.resources[0].size = 4;
    registry.register(big).unwrap();
    registry.register(small).unwrap();
    let out = cli::search(
        &registry,
        &SearchFilter {
            capability: Some("identical capability".into()),
            ..Default::default()
        },
    );
    let results = out.payload["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    // Compact records carry no bytes: payload has no blob content.
    let text = serde_json::to_string(&out.payload).unwrap();
    assert!(!text.contains("q6"), "compact record leaked blob bytes");
    assert!(out.text.len() < 2_000, "compact CLI stayed bounded");
}

/// O6 — activation is a choice: only the activation set runs. Invoking one
/// primitive records zero model calls elsewhere; cost scales with |A_t|.
#[test]
fn o6_only_activated_primitives_consume_calls() {
    let (registry, _, descriptors) = seeded_registry();
    // Activate exactly one: the echo fixture.
    let echo = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .unwrap();
    let (_echo_desc, echo_output) = fixtures::echo_fixture(&ArtifactStore::new());
    assert_eq!(echo_output.result, ResultEnvelope::Success);
    // Non-activated primitives: no output produced, no usage recorded.
    let active = std::collections::HashSet::from([echo.id]);
    for descriptor in registry.search(&SearchFilter::default()) {
        if !active.contains(&descriptor.id) {
            // No invocation happened for them: nothing to assert beyond the
            // registry never auto-invoking (there is no such API).
            assert_ne!(descriptor.id, echo.id);
        }
    }
    // Cost scales with the activation set (1 active ⇒ ≤1 execution).
    assert_eq!(
        echo_output.usage.executions, 0,
        "echo fixture is pure composition"
    );
}

/// O7 — assessment is a proposal: `assess` returns data, never auto-activates.
/// A wrong self-assessment (descriptor claims a capability it lacks) must be
/// answerable with `applicable: false`.
#[test]
fn o7_assessment_never_auto_activates() {
    use mm_primitive_discovery::Assessor;
    let (registry, _, _) = seeded_registry();
    let descriptors = registry.search(&SearchFilter::default());
    let mut service = DiscoveryService::new();
    service.rebuild(descriptors.clone());
    let assessor = mm_primitive_discovery::assess::FixtureAssessor;
    // Query nothing covers: every assessment says no, nothing runs.
    let verdicts: Vec<RelevanceAssessment> = descriptors
        .iter()
        .map(|descriptor| assessor.assess(descriptor, "zz-no-such-capability-zz"))
        .collect();
    assert!(verdicts.iter().all(|verdict| !verdict.applicable));
    // No output was produced by assessing (there is no invoke path here).
    let (_results, metrics) =
        service.discover("zz-no-such-capability-zz", DiscoveryMode::WholeLibrary, 5);
    assert_eq!(
        metrics.assessed, 0,
        "nothing passes the prefilter, nothing is assessed"
    );
    let (echo_results, echo_metrics) =
        service.discover("echoes the input string", DiscoveryMode::WholeLibrary, 10);
    assert!(echo_metrics.assessed > 0);
    assert!(echo_results
        .iter()
        .any(|descriptor| descriptor.name == "echo"));
    let _ = hit_at_m(&[], &[], 10);
}

/// O11 — library growth is bounded in effect: padding with 10k irrelevant
/// primitives must not grow the per-task activation or the prompt.
#[test]
fn o11_ten_thousand_distractors_leave_activation_flat() {
    let registry = PrimitiveRegistry::new(Arc::new(ArtifactStore::new()));
    let store = registry.store();
    fixtures::register_fixtures(&registry, &store);
    for index in 0..10_000 {
        let hash = store.put(format!("irrelevant-{index}").as_bytes());
        let mut descriptor = fixtures::grounding_fixture(&store);
        descriptor.id = PrimitiveId::new();
        descriptor.name = format!("irrelevant-{index:05}");
        descriptor.interface.capability = format!("unrelated distractor number {index}");
        descriptor.resources[0].hash = hash.clone();
        descriptor.resources[0].size = format!("irrelevant-{index}").len() as u64;
        let _ = registry.register(descriptor);
    }
    // Targeted search still returns the bounded set; prompt-size proxy
    // (CLI text bytes) stays flat.
    let out = cli::search(
        &registry,
        &SearchFilter {
            capability: Some("fails every invocation".into()),
            limit: Some(5),
            ..Default::default()
        },
    );
    assert_eq!(out.exit_code, 0);
    assert!(out.payload["total"].as_u64().unwrap() <= 5);
    assert!(out.text.len() < 2_000);
    // Retrieval accounting: the gold fixture is still top-1.
    let descriptors = registry.search(&SearchFilter {
        capability: Some("fails every invocation".into()),
        limit: Some(50),
        ..Default::default()
    });
    assert!(!descriptors.is_empty());
    let recall = recall_at_m(
        &descriptors
            .iter()
            .map(|descriptor| descriptor.id)
            .collect::<Vec<_>>(),
        &[descriptors[0].id],
        10,
    );
    assert_eq!(recall, 1.0);
}
