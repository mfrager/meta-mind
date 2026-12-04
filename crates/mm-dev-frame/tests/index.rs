//! Index tests: symbols, imports, consumers, test association, refresh on
//! drift, generated-file exclusion.

mod common;

use common::{index_repo, write_fixture_repo};

#[test]
fn index_symbols_imports_consumers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    assert_eq!(index.components.len(), 6, "4 src + lib + heldout test");
    let types = &index.components["src/types.rs"];
    assert!(
        types.symbols.iter().any(|symbol| symbol.contains("UserId")),
        "{:?}",
        types.symbols
    );
    let api = &index.components["src/api.rs"];
    assert!(
        api.dependencies.iter().any(|dep| dep == "src/types.rs"),
        "{:?}",
        api.dependencies
    );
    assert!(
        api.dependencies.iter().any(|dep| dep == "src/model.rs"),
        "{:?}",
        api.dependencies
    );
    // Consumers: types is read by model, api, auth.
    let mut consumers = index.components["src/types.rs"].consumers.clone();
    consumers.sort();
    assert_eq!(consumers, vec!["src/api.rs", "src/auth.rs", "src/model.rs"]);
    // Held-out test associated, not indexed as a component owner.
    let heldout = &index.components["tests/heldout.rs"];
    assert!(heldout.tests.contains(&"tests/heldout.rs".to_string()));
}

#[test]
fn dependency_and_impact_closures() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let index = index_repo(&root);
    let closure = index.dependency_closure(&["src/api.rs".to_string()]);
    assert!(closure.contains("src/types.rs"));
    assert!(closure.contains("src/model.rs"));
    // Impact: changing types ripples to model, api, auth.
    let impact = index.impact_closure(&["src/types.rs".to_string()]);
    assert!(impact.contains("src/model.rs"), "{impact:?}");
    assert!(impact.contains("src/api.rs"), "{impact:?}");
    assert!(impact.contains("src/auth.rs"), "{impact:?}");
    assert!(
        !impact.contains("src/types.rs"),
        "seed is not its own impact"
    );
}

#[test]
fn refresh_picks_up_new_import() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    let mut index = index_repo(&root);
    assert!(!index.components["src/auth.rs"]
        .dependencies
        .contains(&"src/model.rs".to_string()));
    // Drift: an edit adds an import; refresh discovers the edge.
    let auth = std::fs::read_to_string(root.join("src/auth.rs")).expect("read");
    std::fs::write(
        root.join("src/auth.rs"),
        auth.replace(
            "use crate::types::UserId;",
            "use crate::types::UserId;\nuse crate::model::User;",
        ),
    )
    .expect("write");
    index.refresh(&root).expect("refresh");
    assert!(index.components["src/auth.rs"]
        .dependencies
        .contains(&"src/model.rs".to_string()));
}

#[test]
fn generated_file_excluded() {
    // A very large generated file never enters the activation surface.
    let dir = tempfile::tempdir().expect("tempdir");
    let root = write_fixture_repo(dir.path());
    std::fs::create_dir_all(root.join("generated")).expect("mkdir");
    std::fs::write(
        root.join("generated").join("huge.rs"),
        "x".repeat(2_000_000),
    )
    .expect("huge");
    let index = mm_dev_frame::RepositoryIndex::build(&root).expect("index");
    assert!(
        !index.components.contains_key("generated/huge.rs"),
        "generated file excluded"
    );
    // Normal files still indexed.
    assert!(index.components.contains_key("src/api.rs"));
}
