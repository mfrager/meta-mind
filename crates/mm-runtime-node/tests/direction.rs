//! V15 — the clean addition touches one crate plus registration.
//!
//! Dependency direction is enforced off declared *normal* dependencies in
//! `cargo metadata`: `mm-runtime-node` must not depend on the shell
//! adapter or agent crates, and `mm-runtime-manager` must not depend on
//! them either (the anti-pattern patch — a backend reaching into the
//! loop — is rejected here).

use std::collections::{HashMap, HashSet};

/// Declared normal dependencies per package name.
fn normal_deps() -> HashMap<String, HashSet<String>> {
    let output = std::process::Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1"])
        .output()
        .expect("cargo metadata runs");
    assert!(output.status.success());
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("metadata parses");
    let mut deps: HashMap<String, HashSet<String>> = HashMap::new();
    for package in metadata["packages"].as_array().expect("packages") {
        let name = package["name"].as_str().expect("name").to_owned();
        let mut set = HashSet::new();
        for dep in package["dependencies"].as_array().expect("dependencies") {
            // `kind: null` marks a normal dependency (dev/build excluded).
            if dep["kind"].is_null() {
                let rename = dep.get("rename").and_then(|rename| rename.as_str());
                set.insert(
                    rename
                        .unwrap_or_else(|| dep["name"].as_str().expect("dep name"))
                        .to_owned(),
                );
            }
        }
        deps.insert(name, set);
    }
    deps
}

#[test]
fn backend_direction_is_lean() {
    let deps = normal_deps();
    let forbidden = [
        "mm-runtime-bashkit",
        "mm-agent-yoagent",
        "mm-agent",
        "mm-cli",
        "mm-exec-session",
    ];
    for backend in ["mm-runtime-node", "mm-runtime-python", "mm-runtime-manager"] {
        let set = deps
            .get(backend)
            .unwrap_or_else(|| panic!("{backend} in graph"));
        for denied in forbidden {
            assert!(
                !set.contains(denied),
                "{backend} must not depend on {denied} (O16 boundary)"
            );
        }
    }
    // The new backend's own footprint: manager + serialization + async only.
    let node = &deps["mm-runtime-node"];
    let allowed: HashSet<&str> = [
        "mm-runtime-manager",
        "serde",
        "serde_json",
        "thiserror",
        "tokio",
        "tokio-util",
        "async-trait",
        "ulid",
    ]
    .into_iter()
    .collect();
    for dep in node {
        assert!(
            allowed.contains(dep.as_str()),
            "unexpected mm-runtime-node dependency: {dep}"
        );
    }
}
