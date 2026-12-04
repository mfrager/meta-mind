//! Goldens: component pack, delivery report.

mod common;

use common::{arith_pack, write_donor_repo};

#[test]
fn golden_component_pack() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let pack = arith_pack(&donor);
    let links = pack.resource_links();
    insta::assert_json_snapshot!(
        serde_json::json!({
            "contract": pack.contract,
            "closure": pack.closure,
            "provenance": pack.provenance,
            "link_fields": links.iter().map(|link| &link.field).collect::<Vec<_>>(),
            "link_hash_len": links.iter().map(|link| link.hash.len()).collect::<Vec<_>>(),
        }),
        @r###"
    {
      "closure": {
        "external": [],
        "internal": [
          "src/types.rs"
        ]
      },
      "contract": {
        "behavior": [
          "plus-one"
        ],
        "exports": [
          "fn:plus_one"
        ],
        "external": [],
        "module_path": "src/arith.rs"
      },
      "link_fields": [
        "implementation",
        "contract",
        "closure",
        "tests",
        "provenance"
      ],
      "link_hash_len": [
        64,
        64,
        64,
        64,
        64
      ],
      "provenance": {
        "commit": "abc123",
        "donor_repo": "donor",
        "license": "MIT"
      }
    }
    "###);
}

#[test]
fn golden_delivery_report() {
    // Five tasks: four admissible (one perfect, one partial), one below
    // the margin. Ceiling 1.0 (original sources), floor 0.0 (empty tree).
    let tasks = vec![
        mm_code_frame::DeliveryScore {
            task: "t1".into(),
            checks_passed: 9,
            checks_failed: 0,
            execution_completed: true,
            provenance_confirmed: true,
        },
        mm_code_frame::DeliveryScore {
            task: "t2".into(),
            checks_passed: 7,
            checks_failed: 1,
            execution_completed: true,
            provenance_confirmed: true,
        },
        mm_code_frame::DeliveryScore {
            task: "t3".into(),
            checks_passed: 3,
            checks_failed: 0,
            execution_completed: true,
            provenance_confirmed: true,
        },
    ];
    let report = mm_code_frame::delivery::report(&tasks, 1.0, 0.0);
    insta::assert_json_snapshot!(report, @r###"
    {
      "score": 0.9375,
      "admissible": 2,
      "inadmissible": 1,
      "zero_rate": 0.0,
      "ceiling": 1.0,
      "floor": 0.0
    }
    "###);
}
