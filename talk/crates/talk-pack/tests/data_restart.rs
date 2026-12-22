//! Phase 2 restart persistence.

mod common;

use std::sync::Arc;

use common::{set, set_items, value, PROMPT};
use talk_pack::data::DataService;
use talk_pack::runtime::DataStore;
use talk_pack::{DataSettings, IdentityService, RdfStore};

#[test]
fn data_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graph");

    let snapshot_before = {
        let rdf = Arc::new(RdfStore::open(&path).unwrap());
        let service = DataService::open(rdf.clone(), DataSettings::default(), Some(PROMPT)).unwrap();
        assert!(set(&service, "user.name", "Ada").ok);
        assert!(set(&service, "conversation.topic", "Persisted Topic").ok);
        assert!(set(&service, "projects.language", "Rust").ok);
        assert!(service
            .apply(&set_items(&[
                ("knowledge.oxigraph", "RDF store"),
                ("personality.style", "Curious and candid."),
            ]))
            .unwrap()
            .ok);
        let snapshot = service.snapshot().unwrap();
        assert_eq!(rdf.read_name().unwrap().as_deref(), Some("Ada"));
        snapshot
    };

    let rdf = Arc::new(RdfStore::open(&path).unwrap());
    let service = DataService::open(rdf.clone(), DataSettings::default(), Some(PROMPT)).unwrap();
    let snapshot_after = service.snapshot().unwrap();
    assert_eq!(snapshot_after, snapshot_before);
    assert_eq!(
        value(&service, "conversation.topic").as_deref(),
        Some("Persisted Topic")
    );
    assert_eq!(value(&service, "user.name").as_deref(), Some("Ada"));
    assert_eq!(rdf.read_name().unwrap().as_deref(), Some("Ada"));
}
