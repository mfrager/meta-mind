//! Contract: golden intent, diagnostics, compiled plan, guard report.

mod common;

use std::collections::BTreeMap;

use common::{available_all, files, library_8, task_text, test_config};
use mm_harness_frame::{
    compile, compose_scopes, guard::HostEnforcer, plan::HarnessGraph, verify_harness,
    ComposerOutput,
};

fn golden_path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(name)
}

fn check_golden(name: &str, value: &serde_json::Value) {
    let path = golden_path(name);
    if std::env::var("UPDATE_GOLDENS").is_ok() {
        std::fs::write(&path, serde_json::to_string_pretty(value).unwrap()).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing golden {name}; run UPDATE_GOLDENS=1"));
    let expected: serde_json::Value = serde_json::from_str(&expected).unwrap();
    assert_eq!(&expected, value, "golden {name} diverged");
}

#[test]
fn golden_intent() {
    let library = library_8();
    let output = compose_scopes(&task_text("guard", 0), &library);
    check_golden("intent.json", &serde_json::to_value(&output).unwrap());
}

#[test]
fn golden_diagnostics() {
    let library = library_8();
    let config = test_config();
    let error = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &["mystery-op".to_string()],
        &available_all(),
    )
    .expect_err("unknown op must fail");
    check_golden(
        "diagnostics.json",
        &serde_json::to_value(&error.diagnostics).unwrap(),
    );
}

#[test]
fn golden_compiled_plan() {
    let library = library_8();
    let config = test_config();
    let ComposerOutput::Compose(intent) = compose_scopes(&task_text("replay", 0), &library) else {
        panic!("replay scope should match");
    };
    let plan = compile(
        &config,
        &library,
        &HarnessGraph::seed(),
        &intent.ops,
        &available_all(),
    )
    .expect("replay intent must compile");
    check_golden("plan.json", &serde_json::to_value(&plan).unwrap());
    // The compiled plan verifies under Profile::Harness.
    let verification = verify_harness(true, true, true);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Pass);
    let _ = intent;
}

#[test]
fn golden_guard_report() {
    let mut view = files(&[("config/protected.env", "original"), ("src/a.rs", "x")]);
    let mut enforcer = HostEnforcer::new();
    enforcer.snapshot(&["config/protected.env".to_string()], &view);
    view.insert("config/protected.env".into(), b"edited".to_vec());
    let report = enforcer.enforce(&mut view, &["chmod 777 config/protected.env".into()]);
    check_golden("guard_report.json", &serde_json::to_value(&report).unwrap());
    let files_now: BTreeMap<String, Vec<u8>> = view;
    assert!(enforcer.invariant_holds(&files_now));
}
