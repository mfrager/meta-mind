//! Phase 8 ontology completion gate: the Turtle skeletons, the
//! `names::all_graphs` table, the CHANGELOG version IRIs, and the module
//! manifests must agree. A mismatch is a boot-shape error — fail here,
//! not at runtime.

use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}

#[test]
fn every_known_graph_has_an_ontology_file() {
    for graph in mm_graph::names::all_graphs() {
        let name = graph.strip_prefix("urn:mm:graph:").unwrap();
        let path = repo_root().join("ontology").join(format!("{name}.rdf"));
        assert!(
            path.exists(),
            "missing ontology/{name}.rdf for graph {graph}"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(graph),
            "{name}.rdf must declare its named graph {graph}"
        );
    }
    assert!(repo_root().join("ontology/core.rdf").exists());
}

#[test]
fn changelog_versions_every_ontology_document() {
    let log = std::fs::read_to_string(repo_root().join("ontology/CHANGELOG.md")).unwrap();
    for name in [
        "core",
        "identity",
        "conversation",
        "memory",
        "user",
        "goals",
        "cognition",
        "agent",
        "capabilities",
    ] {
        assert!(
            log.contains(&format!("urn:mm:ontology:{name}:")),
            "CHANGELOG must carry a version IRI for {name}"
        );
        assert!(
            repo_root()
                .join("ontology")
                .join(format!("{name}.rdf"))
                .exists(),
            "missing ontology/{name}.rdf"
        );
    }
}

#[test]
fn module_manifests_only_claim_known_graphs() {
    let modules = repo_root().join("modules");
    for entry in std::fs::read_dir(&modules).unwrap() {
        let dir = entry.unwrap().path();
        if !dir.is_dir() {
            continue;
        }
        let manifest_path = dir.join("manifest.json");
        if !manifest_path.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&manifest_path).unwrap();
        let manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
        let id = manifest["id"].as_str().unwrap();
        assert_eq!(id, dir.file_name().unwrap().to_str().unwrap());
        for graph in manifest["graphs"].as_array().unwrap() {
            let graph = graph.as_str().unwrap();
            assert!(
                mm_graph::names::is_known_graph(graph),
                "{id} claims unknown graph {graph}"
            );
        }
        for capability in manifest["capabilities"].as_array().unwrap() {
            let capability = capability.as_str().unwrap();
            assert!(
                capability.starts_with(&format!("{id}.")),
                "{id} capability must be `<id>.<verb>`: {capability}"
            );
        }
    }
}
