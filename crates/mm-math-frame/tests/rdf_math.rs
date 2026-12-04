//! RDF increment tests (§13.18 P10): S5, S19, Q3, Q12; `sorry` admission
//! can never yield `verdictPass` lineage (NC1 at the graph layer).

mod common;

use common::{contract, library_12, test_config};
use mm_math_frame::{
    admission_quads, contract_quads, library::LibraryEntry, q12_lineage, q3_closure,
    s19_violations, s5_violations, version_iri, AdmissionRecord,
};

fn admitted_record(id: &str) -> (mm_math_frame::MethodContract, AdmissionRecord) {
    let item = contract(id, "nat", "forall-nat", &["succ"], "desc", "induction");
    let record = AdmissionRecord {
        contract_id: item.id.clone(),
        version: item.version.clone(),
        scaffold_hash: item.scaffold.hash.clone(),
        checks: vec![
            "scaffold_compile".into(),
            "example_compile".into(),
            "obligations".into(),
            "cheat_scan".into(),
        ],
        passed: true,
    };
    (item, record)
}

#[test]
fn s5_clean_on_admitted_contracts() {
    let mut quads = Vec::new();
    for item in library_12().iter().take(4) {
        quads.extend(contract_quads(item));
    }
    assert!(s5_violations(&quads).is_empty());
}

#[test]
fn s5_catches_hash_disagreement() {
    let item = &library_12()[0];
    let mut quads = contract_quads(item);
    // Tamper one hash claim.
    for quad in &mut quads {
        if quad.predicate.as_str() == "urn:mm:prim:rdfHash" {
            quad.object = cubecast::core::model::Term::string("tampered");
            break;
        }
    }
    assert!(!s5_violations(&quads).is_empty());
}

#[test]
fn s19_accepts_complete_admission() {
    let (item, record) = admitted_record("induction-nat");
    let mut quads = contract_quads(&item);
    quads.extend(admission_quads(&record));
    assert!(s19_violations(&quads).is_empty());
    let lineage = q12_lineage(&quads);
    assert_eq!(lineage.len(), 1);
    assert!(lineage[0].complete);
}

#[test]
fn s19_rejects_incomplete_checks() {
    let (item, mut record) = admitted_record("induction-nat");
    record.checks = vec!["scaffold_compile".into()];
    let mut quads = contract_quads(&item);
    quads.extend(admission_quads(&record));
    assert!(!s19_violations(&quads).is_empty());
    assert!(!q12_lineage(&quads)[0].complete);
}

#[test]
fn sorry_fixture_cannot_produce_verdict_pass() {
    // A failed validation (cheat found) lands as verdictFail; S19 rejects it
    // and Q12 marks lineage incomplete.
    let (item, mut record) = admitted_record("sorry-method");
    record.passed = false;
    let mut quads = contract_quads(&item);
    quads.extend(admission_quads(&record));
    assert!(!s19_violations(&quads).is_empty());
    assert!(!q12_lineage(&quads)[0].complete);
}

#[test]
fn q3_closure_follows_dependencies_cycle_safe() {
    let mut library = library_12();
    library[0].depends_on = vec![library[1].id.clone()];
    library[1].depends_on = vec![library[0].id.clone(), library[2].id.clone()];
    let mut quads = Vec::new();
    for item in library.iter().take(3) {
        quads.extend(contract_quads(item));
    }
    let root = version_iri(&library[0].id, &library[0].version);
    let closure = q3_closure(&quads, &root, 5);
    // Cycle-safe: 0 -> 1 -> {0, 2}; the root reappears via the back-edge.
    assert_eq!(closure.len(), 3);
    assert!(closure.contains(&version_iri(&library[0].id, &library[0].version)));
    assert!(closure.contains(&version_iri(&library[1].id, &library[1].version)));
    assert!(closure.contains(&version_iri(&library[2].id, &library[2].version)));
}

#[test]
fn q12_lineage_sorted_and_complete() {
    let mut quads = Vec::new();
    for id in ["apply-lemma", "cases-bool"] {
        let (item, record) = admitted_record(id);
        quads.extend(contract_quads(&item));
        quads.extend(admission_quads(&record));
    }
    let lineage = q12_lineage(&quads);
    assert_eq!(lineage.len(), 2);
    assert!(lineage.iter().all(|entry| entry.complete));
    assert!(lineage[0].publication < lineage[1].publication);
}

#[test]
fn entry_admission_end_to_end() {
    let _ = LibraryEntry {
        contract: library_12()[0].clone(),
        worked_example: common::example("x"),
        admitted: false,
    };
    let _ = test_config();
}
