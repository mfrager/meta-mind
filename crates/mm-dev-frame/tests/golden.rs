//! Goldens: preserved-work diff, induced-library record, telemetry shape.

mod common;

use mm_primitive_core::TaskId;

use common::{copy_tree, write_fixture_repo};

#[test]
fn golden_preserved_work_diff() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let before = mm_dev_frame::harness::hash_tree(&root);
    std::fs::write(root.join("src/api.rs"), common::API_FIXED).expect("edit");
    let after = mm_dev_frame::harness::hash_tree(&root);
    let diff = mm_dev_frame::Snapshot::preserved_work(&before, &after);
    assert_eq!(diff.revised, vec!["src/api.rs".to_string()]);
    assert!(diff.preserved.contains(&"src/types.rs".to_string()));
    insta::assert_json_snapshot!(
        serde_json::json!({
            "revised": diff.revised,
            "preserved_count": diff.preserved.len(),
            "ratio_rounded": (diff.ratio * 100.0).round() / 100.0,
        }),
        @r###"
    {
      "preserved_count": 6,
      "ratio_rounded": 0.86,
      "revised": [
        "src/api.rs"
      ]
    }
    "###);
}

#[test]
fn golden_induced_record() {
    // A file created during the task registers as an unpublished candidate.
    let mut library = mm_dev_frame::InducedLibrary::new();
    let task = TaskId::new();
    let record = library
        .register("src/new_feature.rs", &task, vec!["fn:render".into()])
        .clone();
    assert!(!record.published);
    assert_eq!(
        record.provenance,
        format!("created in task {}", task.as_string())
    );
    assert!(library.none_published());
    insta::assert_json_snapshot!(
        serde_json::json!({
            "path": record.path,
            "symbols": record.symbols,
            "published": record.published,
            "provenance_prefix": record.provenance.starts_with("created in task "),
        }),
        @r###"
    {
      "path": "src/new_feature.rs",
      "provenance_prefix": true,
      "published": false,
      "symbols": [
        "fn:render"
      ]
    }
    "###);
}

#[test]
fn golden_component_shape() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = common::index_repo(&root);
    let api = &index.components["src/api.rs"];
    insta::assert_json_snapshot!(
        serde_json::json!({
            "path": api.path,
            "language": api.language,
            "symbols": api.symbols,
            "dependencies": api.dependencies,
            "consumers": api.consumers,
        }),
        @r###"
    {
      "consumers": [],
      "dependencies": [
        "src/model.rs",
        "src/types.rs"
      ],
      "language": "rust",
      "path": "src/api.rs",
      "symbols": [
        "fn:format_id",
        "fn:get_user"
      ]
    }
    "###);
}

#[test]
fn copy_tree_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let dest = dir.path().join("copy");
    copy_tree(&root, &dest);
    let before = mm_dev_frame::harness::hash_tree(&root);
    let after = mm_dev_frame::harness::hash_tree(&dest);
    assert_eq!(before, after);
}
