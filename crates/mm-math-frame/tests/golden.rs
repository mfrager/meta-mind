//! Contract tests: golden proposal, ranking, diagnostic mapping, admission.

mod common;

use common::{contract, goals_10, library_12, test_config, ScriptedAssessor};
use mm_math_frame::{
    admit_with_stub,
    advertise::{advertise, DeterministicAssessor},
    gate::{apply_gate, rank, runoff},
    library::LibraryEntry,
    parse_diagnostics, Assessor as _,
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
fn golden_proposal() {
    let library = library_12();
    let (goal, _) = &goals_10()[0];
    let contract = library
        .iter()
        .find(|item| item.id == "induction-nat")
        .unwrap();
    let proposal = DeterministicAssessor.assess(contract, goal);
    check_golden("proposal.json", &serde_json::to_value(&proposal).unwrap());
}

#[test]
fn golden_ranking() {
    let library = library_12();
    let (goal, _) = &goals_10()[3];
    let assessor = ScriptedAssessor::for_goals(&goals_10()[3..4], &library);
    let mut proposals = advertise(&library, goal, &assessor, 16);
    apply_gate(&mut proposals, &library, goal);
    rank(&mut proposals);
    let swaps = runoff(&mut proposals, goal, 10);
    let value = serde_json::json!({
        "ranked": proposals.iter().map(|item| &item.contract_id).collect::<Vec<_>>(),
        "roles": proposals.iter().map(|item| format!("{:?}", item.role)).collect::<Vec<_>>(),
        "swaps": swaps,
    });
    check_golden("ranking.json", &value);
}

#[test]
fn golden_diagnostic_mapping() {
    let output = "Main.lean:3:5: error: unsolved goals\nMain.lean:7:1: warning: unused variable `h`\nMain.lean:9:0: info: all done";
    let diagnostics = parse_diagnostics(output);
    check_golden(
        "diagnostic_mapping.json",
        &serde_json::to_value(&diagnostics).unwrap(),
    );
}

#[tokio::test]
async fn golden_admission_record() {
    let config = test_config();
    let item = contract(
        "induction-nat",
        "nat",
        "forall-nat",
        &["succ", "zero"],
        "reasoning about counting numbers",
        "induction",
    );
    let mut entry = LibraryEntry {
        contract: item,
        worked_example: common::example("induction-nat"),
        admitted: false,
    };
    let record = admit_with_stub(&config, &mut entry).await.unwrap();
    assert!(entry.admitted);
    check_golden("admission.json", &serde_json::to_value(&record).unwrap());
}
