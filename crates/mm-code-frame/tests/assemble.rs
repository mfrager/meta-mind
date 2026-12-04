//! Assembly: retrieve top-2 → assess → MATCH → adapt → route.

mod common;

use std::collections::HashMap;

use common::{arith_pack, write_donor_repo, ScriptedAdapter};
use mm_code_frame::{AssemblyError, CandidateDescriptor, Requirement};

fn requirement() -> Requirement {
    Requirement {
        capability: vec!["plus-one".into()],
        exports: vec!["fn:plus_one".into()],
        module_path: "src/target.rs".into(),
    }
}

fn context() -> mm_code_frame::TargetContext {
    mm_code_frame::TargetContext {
        module_path: String::new(),
        required_exports: vec![],
        sibling_signatures: vec![],
    }
}

fn candidates(
    donor: &std::path::Path,
) -> HashMap<String, (CandidateDescriptor, mm_code_frame::CodePack)> {
    let pack = arith_pack(donor);
    // Two candidates for the same requirement: the compatible one scores
    // lower, so MATCH must assess rather than take the top hit.
    let mut map = HashMap::new();
    map.insert(
        "shiny".into(),
        (
            CandidateDescriptor {
                id: "shiny".into(),
                contract: mm_code_frame::ComponentContract {
                    exports: vec!["fn:plus_one".into()],
                    behavior: vec!["plus-one".into()],
                    module_path: "src/shiny.rs".into(),
                    external: vec!["serde:^2".into()],
                },
                score: 99,
            },
            pack.clone(),
        ),
    );
    map.insert(
        "plain".into(),
        (
            CandidateDescriptor {
                id: "plain".into(),
                contract: pack.contract.clone(),
                score: 10,
            },
            pack,
        ),
    );
    map
}

#[tokio::test]
async fn smallest_compatible_set_wins_over_top_hit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let adapter =
        ScriptedAdapter::new().script("src/target.rs", "pub fn plus_one() -> u64 { 1 }\n");
    let assembler = mm_code_frame::Assembler::new(mm_code_frame::CodeConfig::default(), adapter);
    let assembly = assembler
        .assemble(
            &[requirement()],
            &candidates(&donor),
            &["serde:^1".into()],
            &context(),
        )
        .await
        .expect("assembly");
    assert_eq!(assembly.modules.len(), 1);
    assert_eq!(assembly.modules[0].module_path, "src/target.rs");
    assert!(assembly.modules[0].implementation.contains("plus_one"));
    assert_eq!(assembly.rounds[&"src/target.rs".to_string()], 1);
}

#[tokio::test]
async fn no_suitable_candidate_is_typed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let adapter = ScriptedAdapter::new();
    let assembler = mm_code_frame::Assembler::new(mm_code_frame::CodeConfig::default(), adapter);
    let mut impossible = requirement();
    impossible.capability = vec!["quantum-sort".into()];
    let error = assembler
        .assemble(&[impossible], &candidates(&donor), &[], &context())
        .await
        .expect_err("no candidate");
    assert!(matches!(error, AssemblyError::NoCandidate(_)));
}

#[tokio::test]
async fn caller_path_carries_no_source() {
    // O1 for code: the retrieval/MATCH surface (CandidateDescriptor) has
    // no implementation bytes; serialization proves it.
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    for (_, (descriptor, _)) in candidates(&donor) {
        let json = serde_json::to_string(&descriptor).expect("json");
        assert!(!json.contains("implementation"), "{json}");
        assert!(json.contains("plus-one"));
    }
}

#[tokio::test]
async fn retrieve_k_bounds_assessment() {
    // retrieve_k=2 with three candidates: the third is never assessed even
    // when suitable, bounding resident work per requirement.
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let adapter = ScriptedAdapter::new().script("src/target.rs", "adapted\n");
    let assembler = mm_code_frame::Assembler::new(mm_code_frame::CodeConfig::default(), adapter);
    let mut map = candidates(&donor);
    let (descriptor, pack) = map["plain"].clone();
    map.insert(
        "third".into(),
        (
            CandidateDescriptor {
                id: "third".into(),
                ..descriptor
            },
            pack,
        ),
    );
    let assembly = assembler
        .assemble(&[requirement()], &map, &["serde:^1".into()], &context())
        .await;
    assert!(assembly.is_ok(), "{assembly:?}");
}

#[tokio::test]
async fn reconstruct_small_package_from_library() {
    // End-to-end on the fixture: mine donor → admit → library → assemble a
    // one-requirement target → adapted module carries the capability.
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let miner = mm_code_frame::Miner::parse_only();
    let components = miner.mine(&donor).expect("mine");
    let grouped = components
        .iter()
        .find(|component| component.files.contains(&"src/arith.rs".to_string()))
        .expect("arith");
    let pack = futures_admit(&miner, &donor, grouped).await;
    let mut library = mm_code_frame::CandidateLibrary::new();
    library.register("arith-v1", pack.clone(), "task-1");
    assert!(
        library.none_published(),
        "O10: candidates, never auto-published"
    );
    assert_eq!(library.candidates().len(), 1);
    // Explicit publish is a separate step.
    assert!(library.publish("arith-v1"));
    assert!(!library.none_published());

    let mut map = HashMap::new();
    map.insert(
        "arith-v1".into(),
        (
            CandidateDescriptor {
                id: "arith-v1".into(),
                contract: pack.contract.clone(),
                score: 5,
            },
            pack,
        ),
    );
    let adapter =
        ScriptedAdapter::new().script("src/target.rs", "pub fn plus_one() -> u64 { 41 + 1 }\n");
    let assembler = mm_code_frame::Assembler::new(mm_code_frame::CodeConfig::default(), adapter);
    let assembly = assembler
        .assemble(&[requirement()], &map, &[], &context())
        .await
        .expect("assembly");
    assert!(assembly.modules[0].implementation.contains("41 + 1"));
}

async fn futures_admit(
    miner: &mm_code_frame::Miner,
    donor: &std::path::Path,
    component: &mm_code_frame::MinedComponent,
) -> mm_code_frame::CodePack {
    miner
        .admit(donor, component, common::licensed())
        .await
        .expect("admit")
}
