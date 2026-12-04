//! Unit tests: gate rules, lexicographic ranking with ties, diagnostic
//! parser, cheat detector.

mod common;

use common::{contract, goals_10, library_12};
use mm_math_frame::{
    advertise::Role,
    advertise::{DeterministicAssessor, Goal},
    cheat_scan,
    gate::{gate, rank, GateReason},
    parse_diagnostics, Assessor as _,
};

fn proposal_for(id: &str, goal: &Goal) -> mm_math_frame::MethodProposal {
    let library = library_12();
    let contract = library.iter().find(|item| item.id == id).unwrap().clone();
    DeterministicAssessor.assess(&contract, goal)
}

#[test]
fn gate_demotes_unoffered_main() {
    let library = library_12();
    let (goal, _) = &goals_10()[0];
    let contract = library
        .iter()
        .find(|item| item.id == "induction-nat")
        .unwrap();
    let mut proposal = proposal_for("induction-nat", goal);
    proposal.offers = false;
    proposal.role = Role::Main;
    let (role, reason) = gate(&proposal, contract, goal);
    assert_eq!(role, Role::Support);
    assert_eq!(reason, GateReason::NotOffered);
}

#[test]
fn gate_demotes_ungrounded_target() {
    let library = library_12();
    let goal = Goal {
        text: "something entirely unrelated".into(),
        head: "other".into(),
        subterms: vec!["zzz".into()],
        domain: "nat".into(),
    };
    let contract = library
        .iter()
        .find(|item| item.id == "induction-nat")
        .unwrap();
    let mut proposal = proposal_for("induction-nat", &goal);
    proposal.role = Role::Main;
    proposal.offers = true;
    let (role, reason) = gate(&proposal, contract, &goal);
    assert_eq!(role, Role::Support);
    assert_eq!(reason, GateReason::UngroundedTarget);
}

#[test]
fn gate_demotes_vague_action() {
    let library = library_12();
    let (goal, _) = &goals_10()[0];
    let contract = library
        .iter()
        .find(|item| item.id == "induction-nat")
        .unwrap();
    let mut proposal = proposal_for("induction-nat", goal);
    proposal.role = Role::Main;
    proposal.offers = true;
    proposal.action = "auto".into();
    let (role, reason) = gate(&proposal, contract, goal);
    assert_eq!(role, Role::Support);
    assert_eq!(reason, GateReason::VagueAction);
}

#[test]
fn gate_demotes_unsupported_evidence() {
    let library = library_12();
    let (goal, _) = &goals_10()[0];
    let contract = library
        .iter()
        .find(|item| item.id == "induction-nat")
        .unwrap();
    let mut proposal = proposal_for("induction-nat", goal);
    proposal.role = Role::Main;
    proposal.offers = true;
    proposal.supporting_evidence = vec!["no-such-material".into()];
    let (role, reason) = gate(&proposal, contract, goal);
    assert_eq!(role, Role::Support);
    assert_eq!(reason, GateReason::UnsupportedEvidence);
}

#[test]
fn gate_keeps_supported_main() {
    let library = library_12();
    let (goal, _) = &goals_10()[0];
    let contract = library
        .iter()
        .find(|item| item.id == "induction-nat")
        .unwrap();
    let mut proposal = proposal_for("induction-nat", goal);
    proposal.role = Role::Main;
    proposal.offers = true;
    let (role, reason) = gate(&proposal, contract, goal);
    assert_eq!(role, Role::Main);
    assert_eq!(reason, GateReason::Kept);
}

#[test]
fn ranking_is_lexicographic_with_deterministic_ties() {
    let mut proposals = vec![
        mm_math_frame::MethodProposal {
            contract_id: "b".into(),
            target_instance: "x".into(),
            action: "induction n".into(),
            required_facts: vec![],
            supporting_evidence: vec![],
            offers: true,
            role: Role::Main,
            score: 0.8,
        },
        mm_math_frame::MethodProposal {
            contract_id: "a".into(),
            target_instance: "x".into(),
            action: "cases n".into(),
            required_facts: vec![],
            supporting_evidence: vec![],
            offers: true,
            role: Role::Main,
            score: 0.8,
        },
        mm_math_frame::MethodProposal {
            contract_id: "c".into(),
            target_instance: "x".into(),
            action: "simp".into(),
            required_facts: vec![],
            supporting_evidence: vec![],
            offers: false,
            role: Role::Support,
            score: 0.99,
        },
    ];
    rank(&mut proposals);
    // Main tier first even with a lower score; ties break by stable id.
    let order: Vec<&str> = proposals
        .iter()
        .map(|item| item.contract_id.as_str())
        .collect();
    assert_eq!(order, vec!["a", "b", "c"]);
}

#[test]
fn diagnostic_parser_maps_recorded_output() {
    let output = "Main.lean:3:5: error: unsolved goals\nMain.lean:7:1: warning: unused variable\nnote without location";
    let diagnostics = parse_diagnostics(output);
    assert_eq!(diagnostics.len(), 3);
    assert_eq!(diagnostics[0].path, "Main.lean");
    assert_eq!(diagnostics[0].line, 3);
    assert_eq!(diagnostics[0].col, 5);
    assert_eq!(diagnostics[0].code, "error");
    assert_eq!(diagnostics[2].code, "info");
}

#[test]
fn cheat_detector_flags_sorry_and_allows_comment_mention() {
    let allowed = vec!["propext".to_string()];
    let bad = "theorem t : True := sorry\n";
    let kinds = cheat_scan(bad, &allowed);
    assert!(kinds.contains(&mm_math_frame::CheatKind::Sorry));
    let comment = "-- sorry is forbidden here\ntheorem t : True := trivial\n";
    assert!(cheat_scan(comment, &allowed).is_empty());
    assert!(
        cheat_scan("theorem t := by admit\n", &allowed).contains(&mm_math_frame::CheatKind::Admit)
    );
    assert!(cheat_scan("axiom foo : True\n", &allowed).contains(&mm_math_frame::CheatKind::Axiom));
    assert!(cheat_scan("set_option maxHeartbeats 0 in\n", &allowed)
        .contains(&mm_math_frame::CheatKind::SetOption));
}

#[test]
fn contract_without_compiling_scaffold_cannot_admit() {
    let mut bad = contract("bad", "nat", "forall-nat", &["succ"], "desc", "");
    bad.scaffold_source = String::new();
    assert!(!bad.worked_example_valid("theorem x : True := trivial\n"));
}
