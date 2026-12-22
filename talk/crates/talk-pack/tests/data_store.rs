//! Phase 2 data store behavior.

mod common;

use std::sync::Arc;

use common::{delete, delete_items, open_raw, open_settings, set, set_items, value, PROMPT};
use talk_pack::data::DataSettings;
use talk_pack::runtime::DataStore;
use talk_pack::{DataNodeKind, IdentityService, VfsFiles};
use vfs_projection::VfsError;

#[test]
fn data_set_creates_paths() {
    let (_rdf, service) = open_raw(Some(PROMPT));
    let before = service.snapshot().unwrap();
    let result = service
        .apply(&set_items(&[
            ("conversation.topic", "Compact RDF Runtime"),
            ("projects.language", "Rust"),
        ]))
        .unwrap();
    assert!(result.ok, "{:?}", result.error);
    assert_eq!(result.revision, before.revision + 1);
    assert_eq!(value(&service, "conversation.topic").as_deref(), Some("Compact RDF Runtime"));
    assert_eq!(value(&service, "projects.language").as_deref(), Some("Rust"));

    let snapshot = service.snapshot().unwrap();
    assert_eq!(snapshot.revision, result.revision);
    let node = |path: &str| snapshot.nodes.iter().find(|node| node.path.as_str() == path);
    assert_eq!(node("conversation").unwrap().kind, DataNodeKind::Directory);
    assert_eq!(node("projects").unwrap().kind, DataNodeKind::Directory);
    assert_eq!(node("projects.language").unwrap().kind, DataNodeKind::Value);
}

#[test]
fn data_directory_rules() {
    let (_rdf, service) = open_raw(Some(PROMPT));
    assert!(set(&service, "projects.language", "Rust").ok);

    // A set on a non-empty directory fails and changes nothing.
    let failed = set(&service, "projects", "value");
    assert!(!failed.ok);
    assert!(failed.error.unwrap().contains("non-empty directory"));

    // A set whose parent is a value fails.
    let failed = set(&service, "projects.language.child", "x");
    assert!(!failed.ok);
    assert!(failed.error.unwrap().contains("parent"));

    // Replacing an existing value works.
    assert!(set(&service, "projects.language", "RDF").ok);
    assert_eq!(value(&service, "projects.language").as_deref(), Some("RDF"));

    // Delete rejects a non-empty directory.
    let failed = delete(&service, "projects");
    assert!(!failed.ok);
    assert!(failed.error.unwrap().contains("non-empty directory"));

    // Delete removes a value, then the now-empty directory; unknown delete fails.
    assert!(delete(&service, "projects.language").ok);
    assert!(delete(&service, "projects").ok);
    let failed = delete(&service, "projects");
    assert!(!failed.ok);
    assert!(failed.error.unwrap().contains("does not exist"));
}

#[test]
fn data_value_limits() {
    let mut settings = DataSettings::default();
    settings.max_items = 3;
    settings.max_value_bytes = 8;
    settings.max_batch_bytes = 12;
    let (_rdf, service) = open_settings(settings, Some(PROMPT));

    let too_big = set(&service, "projects.language", "123456789");
    assert!(!too_big.ok);
    assert_eq!(too_big.failed_index, Some(0));
    assert_eq!(too_big.path.as_deref(), Some("projects.language"));
    assert!(too_big.error.unwrap().contains("exceeds 8 bytes"));
    assert_eq!(value(&service, "projects.language"), None);

    let batch_too_big = service
        .apply(&set_items(&[
            ("projects.first", "12345678"),
            ("projects.second", "12345678"),
        ]))
        .unwrap();
    assert!(!batch_too_big.ok);
    assert_eq!(batch_too_big.failed_index, Some(1));
    assert_eq!(batch_too_big.path.as_deref(), Some("projects.second"));
    assert!(batch_too_big.error.unwrap().contains("batch value text"));
    assert_eq!(value(&service, "projects.first"), None);

    let too_many = service
        .apply(&set_items(&[
            ("projects.a", "1"),
            ("projects.b", "1"),
            ("projects.c", "1"),
            ("projects.d", "1"),
        ]))
        .unwrap();
    assert!(!too_many.ok);
    assert!(too_many.error.unwrap().contains("too many items"));
    assert_eq!(value(&service, "projects.a"), None);
}

#[test]
fn data_batch_is_atomic() {
    let (_rdf, service) = open_raw(Some(PROMPT));
    assert!(set(&service, "projects.language", "Rust").ok);
    let before = service.snapshot().unwrap();

    let result = service
        .apply(&[
            set_items(&[("projects.name", "Talk")]).remove(0),
            delete_items(&["projects.missing"]).remove(0),
        ])
        .unwrap();
    assert!(!result.ok);
    assert_eq!(result.failed_index, Some(1));
    assert_eq!(result.path.as_deref(), Some("projects.missing"));
    assert!(result.error.unwrap().contains("does not exist"));
    assert_eq!(result.revision, before.revision);

    let after = service.snapshot().unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(value(&service, "projects.language").as_deref(), Some("Rust"));
    assert_eq!(value(&service, "projects.name"), None);
}

#[test]
fn data_protected_path_denied() {
    let (_rdf, service) = open_raw(Some(PROMPT));
    let before = service.snapshot().unwrap();
    for path in [
        "runtime.system_policy",
        "process.1",
        "scheduler.job",
        "conversation.frames.active",
        "conversation.history.folds",
        "identity.role",
        "conversation.session_id",
    ] {
        let result = set(&service, path, "nope");
        assert!(!result.ok, "{path} must fail");
        assert_eq!(result.failed_index, Some(0), "{path}");
        assert_eq!(result.path.as_deref(), Some(path), "{path}");
        assert!(
            result.error.unwrap().contains("Protected path"),
            "{path}"
        );
    }
    let after = service.snapshot().unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.values.len(), before.values.len());
}

#[test]
fn disallowed_root_is_rejected() {
    let mut settings = DataSettings::default();
    settings.allowed_roots = vec!["user".into()];
    let (_rdf, service) = open_settings(settings, Some(PROMPT));
    let result = set(&service, "projects.language", "Rust");
    assert!(!result.ok);
    assert_eq!(result.failed_index, Some(0));
    assert!(result.error.unwrap().contains("not allowed"));
}

#[test]
fn vfs_name_alias_uses_data_tree() {
    let (rdf, service) = open_raw(Some(PROMPT));
    let service = Arc::new(service);
    let files = VfsFiles::with_data(rdf.clone(), rdf.clone(), service.clone()).unwrap();
    assert!(set(&service, "user.name", "Ada").ok);
    assert_eq!(value(&service, "user.name").as_deref(), Some("Ada"));
    assert_eq!(rdf.read_name().unwrap().as_deref(), Some("Ada"));
    assert_eq!(
        talk_pack::EnvironmentFiles::read(&files, "/user/name.txt").unwrap(),
        b"The user's name is: Ada"
    );

    assert!(set(&service, "user.name", "Grace").ok);
    assert_eq!(
        talk_pack::EnvironmentFiles::read(&files, "/user/name.txt").unwrap(),
        b"The user's name is: Grace"
    );
    assert_eq!(rdf.read_name().unwrap().as_deref(), Some("Grace"));

    let invalid = talk_pack::EnvironmentFiles::write(&files, "/user/name.txt", b"   ").unwrap_err();
    assert!(matches!(invalid, VfsError::Denied(_)), "{invalid:?}");
    assert_eq!(value(&service, "user.name").as_deref(), Some("Grace"));
}
