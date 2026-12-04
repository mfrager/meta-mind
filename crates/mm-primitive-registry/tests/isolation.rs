//! Descriptor-isolation probe (driven by `scripts/check-descriptor-isolation.sh`):
//! search/inspect must never open resource blobs.

use std::sync::Arc;

use mm_primitive_registry::{cli, fixtures, ArtifactStore, PrimitiveRegistry, SearchFilter};

#[test]
fn search_and_inspect_open_zero_blobs() {
    let store = Arc::new(ArtifactStore::new());
    let registry = PrimitiveRegistry::new(Arc::clone(&store));
    fixtures::register_fixtures(&registry, &store);

    store.reset_opens();
    let results = registry.search(&SearchFilter::default());
    assert!(!results.is_empty());
    assert_eq!(
        store.opens(),
        0,
        "search opened a resource blob (O1 violated)"
    );

    let first = &results[0];
    let _ = registry.inspect(&first.id, None);
    let _ = cli::inspect(&registry, &first.id, None, true);
    let _ = cli::search(&registry, &SearchFilter::default());
    assert_eq!(
        store.opens(),
        0,
        "inspect opened a resource blob (O1 violated)"
    );
}
