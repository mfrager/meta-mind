//! O4 for code: every carried test retained/rewritten/dropped-with-cause.

mod common;

use common::{node_bin, TOOLCHAIN_ENV};
use mm_code_frame::{CarriedTest, Disposition, DispositionKind, DispositionLedger, TestRunner};

fn carried() -> Vec<CarriedTest> {
    vec![
        CarriedTest {
            name: "adds-suffix".into(),
            backend: "rust".into(),
            command: vec!["placeholder".into()],
        },
        CarriedTest {
            name: "donor-only-api".into(),
            backend: "rust".into(),
            command: vec!["placeholder".into()],
        },
    ]
}

#[test]
fn missing_disposition_rejected() {
    let mut ledger = DispositionLedger::new();
    ledger.record(Disposition {
        test: "adds-suffix".into(),
        kind: DispositionKind::Retained,
        justification: "passes unchanged".into(),
    });
    assert!(!ledger.complete_for(&carried()));
}

#[test]
fn unjustified_drop_rejected() {
    let mut ledger = DispositionLedger::new();
    ledger.record(Disposition {
        test: "adds-suffix".into(),
        kind: DispositionKind::Retained,
        justification: "passes unchanged".into(),
    });
    // "It failed" is not a donor-specific justification.
    ledger.record(Disposition {
        test: "donor-only-api".into(),
        kind: DispositionKind::DroppedDonorSpecific,
        justification: "it failed".into(),
    });
    assert!(!ledger.complete_for(&carried()));
    // A donor-specific justification passes review.
    ledger.record(Disposition {
        test: "donor-only-api".into(),
        kind: DispositionKind::DroppedDonorSpecific,
        justification: "tested donor-only API surface removed in the target".into(),
    });
    assert!(ledger.complete_for(&carried()));
}

#[test]
fn trivial_rewrite_rejected() {
    let contract = mm_code_frame::ComponentContract {
        exports: vec!["fn:plus_one".into()],
        behavior: vec!["plus-one".into()],
        module_path: "src/arith.rs".into(),
        external: vec![],
    };
    // A rewrite that never names the capability is trivial.
    assert!(mm_code_frame::testing::validate_rewrite(
        &contract,
        "adds-suffix",
        "#[test]\nfn ok() {}"
    )
    .is_err());
    assert!(mm_code_frame::testing::validate_rewrite(
        &contract,
        "adds-suffix",
        "#[test]\nfn ok() { assert_eq!(plus_one(&\"a\".into()), \"a+1\"); }"
    )
    .is_ok());
}

#[tokio::test]
async fn runner_executes_per_backend() {
    // Real execution: a rust carried test via cargo and a node carried
    // test via the node binary, in staged trees.
    let dir = tempfile::tempdir().expect("tempdir");
    let rust_tree = dir.path().join("rust-tree");
    std::fs::create_dir_all(&rust_tree).expect("mkdir");
    std::fs::write(
        rust_tree.join("Cargo.toml"),
        "[package]\nname = \"carried\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )
    .expect("manifest");
    std::fs::create_dir_all(rust_tree.join("src")).expect("src");
    std::fs::write(
        rust_tree.join("src").join("lib.rs"),
        "pub fn one() -> u32 { 1 }\n",
    )
    .expect("lib");
    std::fs::write(rust_tree.join("tests").join("placeholder"), "").ok();
    let js_tree = dir.path().join("js-tree");
    std::fs::create_dir_all(&js_tree).expect("mkdir");
    std::fs::write(
        js_tree.join("check.js"),
        "if (1 + 1 !== 2) { process.exit(1); }\n",
    )
    .expect("js");
    let runner = TestRunner::new(
        TOOLCHAIN_ENV.iter().map(|name| name.to_string()).collect(),
        node_bin(),
        common::cargo_bin(),
    );
    let executions = runner
        .run_all(
            &rust_tree,
            &[CarriedTest {
                name: "rust-build".into(),
                backend: "rust".into(),
                command: vec![
                    "build".into(),
                    "--offline".into(),
                    "--target-dir".into(),
                    dir.path()
                        .join("target-rust")
                        .to_string_lossy()
                        .into_owned(),
                ],
            }],
        )
        .await;
    assert!(
        executions[0].passed,
        "rust carried: {}",
        executions[0].output
    );
    let executions = runner
        .run_all(
            &js_tree,
            &[CarriedTest {
                name: "node-check".into(),
                backend: "node".into(),
                command: vec!["check.js".into()],
            }],
        )
        .await;
    assert!(
        executions[0].passed,
        "node carried: {}",
        executions[0].output
    );
    // Unknown backends fail closed, never silently pass.
    let executions = runner
        .run_all(
            &js_tree,
            &[CarriedTest {
                name: "weird".into(),
                backend: "cobol".into(),
                command: vec![],
            }],
        )
        .await;
    assert!(!executions[0].passed);
}
