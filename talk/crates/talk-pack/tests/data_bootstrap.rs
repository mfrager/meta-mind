//! Phase 2 first-boot bootstrap and one-time migration.

mod common;

use std::sync::Arc;

use common::{delete, open_raw, open_with, set, value};
use talk_pack::data::rdf::read_graph_quads;
use talk_pack::data::ROOT_DESCRIPTIONS;
use talk_pack::runtime::{DataStore, IdentityService};
use talk_pack::{DataNodeKind, DataSettings, RdfStore};

#[test]
fn bootstrap_seeds_roots_descriptions_and_assistant_name() {
    let (rdf, service) = common::open_raw(Some("You are Aisling, a careful helper."));
    let snapshot = service.snapshot().unwrap();
    for (root, description) in ROOT_DESCRIPTIONS {
        let node = snapshot
            .nodes
            .iter()
            .find(|node| node.path.as_str() == *root)
            .unwrap_or_else(|| panic!("missing root {root}"));
        assert_eq!(node.kind, DataNodeKind::Directory, "{root}");
        assert_eq!(node.description.as_deref(), Some(*description), "{root}");
    }
    assert_eq!(value(&service, "assistant.name").as_deref(), Some("Aisling"));
    assert_eq!(value(&service, "user.name"), None);
    assert_eq!(rdf.read_name().unwrap(), None);

    let quads = read_graph_quads(&rdf).unwrap();
    let has_value = |subject: &str, predicate: &str, expected: &str| {
        quads.iter().any(|quad| {
            quad.subject.to_string().contains(subject)
                && quad.predicate.to_string() == predicate
                && match &quad.object {
                    cubecast::core::model::Term::Literal(literal) => literal.value == expected,
                    _ => false,
                }
        })
    };
    assert!(has_value("urn:talk:meta:data", "urn:talk:schema_version", "1"));
    assert!(has_value("urn:talk:meta:data", "urn:talk:bootstrap_version", "1"));
}

#[test]
fn bootstrap_defaults_assistant_name_when_prompt_has_no_name() {
    let (_rdf, service) = open_raw(None);
    assert_eq!(value(&service, "assistant.name").as_deref(), Some("Talk"));
    assert_eq!(value(&service, "user.name"), None);
}

#[test]
fn bootstrap_migrates_legacy_name_once() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    rdf.write_name("Ada").unwrap();

    let service = open_with(rdf.clone(), DataSettings::default(), Some(common::PROMPT));
    assert_eq!(value(&service, "user.name").as_deref(), Some("Ada"));
    assert_eq!(rdf.read_name().unwrap().as_deref(), Some("Ada"));

    // The migration is recorded once. Removing the data value and adding an
    // old legacy value again must not re-run the migration.
    assert!(delete(&service, "user.name").ok);
    assert_eq!(rdf.read_name().unwrap(), None);
    rdf.write_name("Grace").unwrap();
    let reopened = open_with(rdf.clone(), DataSettings::default(), Some(common::PROMPT));
    assert_eq!(value(&reopened, "user.name"), None);
    assert_eq!(reopened.snapshot().unwrap().revision, service.snapshot().unwrap().revision);
}

#[test]
fn bootstrap_does_not_overwrite_existing_data_values() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let service = open_with(rdf.clone(), DataSettings::default(), Some(common::PROMPT));
    assert!(set(&service, "assistant.name", "Custom").ok);
    let revision = service.snapshot().unwrap().revision;
    drop(service);

    let reopened = open_with(rdf, DataSettings::default(), Some("You are SomeoneElse, x."));
    assert_eq!(value(&reopened, "assistant.name").as_deref(), Some("Custom"));
    assert_eq!(reopened.snapshot().unwrap().revision, revision);
}
