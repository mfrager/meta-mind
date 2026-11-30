//! Live `.so` roundtrip: build `modules/identity`, load, invoke, unload.
//!
//! The fixture `.so` is built by the test itself (or reused when already
//! built), proving independently compiled modules satisfy the frozen ABI.

use std::path::PathBuf;
use std::process::Command;

use mm_sharedlib::Registry;

fn repo_root() -> PathBuf {
    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .expect("git rev-parse");
    assert!(output.status.success());
    PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
}

fn ensure_identity_artifact() -> PathBuf {
    let root = repo_root();
    let target_dir = root.join("target").join("mm-modules-test").join("identity");
    let lib = target_dir.join("debug").join("libidentity.so");
    if !lib.exists() {
        let status = Command::new("cargo")
            .args([
                "build",
                "--manifest-path",
                root.join("modules/identity/Cargo.toml").to_str().unwrap(),
                "--target-dir",
                target_dir.to_str().unwrap(),
            ])
            .status()
            .expect("cargo build modules/identity");
        assert!(status.success(), "modules/identity must build");
    }
    assert!(lib.exists(), "missing {}", lib.display());
    lib
}

#[test]
fn identity_load_invoke_unload_roundtrip() {
    let lib = ensure_identity_artifact();
    let staging = tempfile::tempdir().unwrap();
    let module_dir = staging.path().join("identity");
    std::fs::create_dir(&module_dir).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modules/identity/manifest.json"),
        module_dir.join("manifest.json"),
    )
    .unwrap();
    std::fs::copy(&lib, module_dir.join("libidentity.so")).unwrap();

    let mut registry = Registry::new();
    let module = registry.load(&module_dir).expect("load identity");
    assert_eq!(module.manifest().id, "identity");
    assert_eq!(module.state(), mm_sharedlib::ModuleState::Active);

    let inspect = registry
        .invoke("identity.inspect", &serde_json::json!({}))
        .unwrap();
    assert_eq!(
        inspect.get("being").and_then(|value| value.as_str()),
        Some("urn:mm:being:self")
    );

    let update = registry
        .invoke("identity.update", &serde_json::json!({"name": "New Name"}))
        .unwrap();
    assert_eq!(update.get("staged"), Some(&serde_json::Value::Bool(true)));

    let bad = registry.invoke("identity.update", &serde_json::json!({}));
    assert!(bad.is_err());

    let missing = registry.invoke("identity.nope", &serde_json::json!({}));
    assert!(matches!(
        missing.unwrap_err(),
        mm_sharedlib::registry::PluginError::NotFound(_)
    ));

    assert_eq!(registry.module_ids(), vec!["identity".to_owned()]);
    registry.unload("identity").expect("unload identity");
    assert!(registry.is_empty());
    assert!(registry
        .invoke("identity.inspect", &serde_json::json!({}))
        .is_err());
}

#[test]
fn unload_while_busy_is_refused() {
    let lib = ensure_identity_artifact();
    let staging = tempfile::tempdir().unwrap();
    let module_dir = staging.path().join("identity");
    std::fs::create_dir(&module_dir).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../modules/identity/manifest.json"),
        module_dir.join("manifest.json"),
    )
    .unwrap();
    std::fs::copy(&lib, module_dir.join("libidentity.so")).unwrap();

    let mut registry = Registry::new();
    let module = registry.load(&module_dir).expect("load identity");
    let _guard = module.hold_for_test();
    let error = registry.unload("identity").unwrap_err();
    assert!(matches!(
        error,
        mm_sharedlib::registry::PluginError::ModuleBusy(_)
    ));
    drop(_guard);
    registry.unload("identity").expect("unload after quiesce");
}
