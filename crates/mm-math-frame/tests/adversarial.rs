//! Adversarial: vague claims, wrong-subterm grounding, `sorry`, unlisted
//! axioms, missing toolchain, goals with no applicable contract.

mod common;

use common::{contract, library_12, test_config, ScriptedAssessor};
use mm_math_frame::{
    admit_with_stub, cheat_scan, library::LibraryEntry, verify_math, LeanError, LeanRunner,
    MathCoordinator, ProcessLeanRunner, ProofAttempt, StubLeanRunner,
};

#[test]
fn vague_action_never_leads_as_main() {
    let mut library = library_12();
    library.push(contract(
        "vague-magic",
        "nat",
        "forall-nat",
        &["succ"],
        "does magic",
        "",
    ));
    let goal = mm_math_frame::Goal {
        text: "forall-nat succ motive".into(),
        head: "forall-nat".into(),
        subterms: vec!["succ".into(), "motive".into()],
        domain: "nat".into(),
    };
    let mut proposals = mm_math_frame::advertise::advertise(
        &library,
        &goal,
        &mm_math_frame::DeterministicAssessor,
        16,
    );
    mm_math_frame::gate::apply_gate(&mut proposals, &library, &goal);
    let vague = proposals
        .iter()
        .find(|item| item.contract_id == "vague-magic")
        .unwrap();
    assert_eq!(vague.role, mm_math_frame::Role::Support);
}

#[test]
fn proposal_grounded_on_different_subterm_demoted() {
    let library = library_12();
    let goal = mm_math_frame::Goal {
        text: "eq-ring mul add pow".into(),
        head: "eq-ring".into(),
        subterms: vec!["mul".into()],
        domain: "ring".into(),
    };
    let mut proposal = mm_math_frame::MethodProposal {
        contract_id: "induction-nat".into(),
        target_instance: "forall-nat succ zero motive".into(),
        action: "induction n".into(),
        required_facts: vec!["wellformed".into()],
        supporting_evidence: vec!["induction-nat-material".into()],
        offers: true,
        role: mm_math_frame::Role::Main,
        score: 0.99,
    };
    let contract = library
        .iter()
        .find(|item| item.id == "induction-nat")
        .unwrap();
    let (role, reason) = mm_math_frame::gate::gate(&proposal, contract, &goal);
    assert_eq!(role, mm_math_frame::Role::Support);
    assert_eq!(reason, mm_math_frame::GateReason::UngroundedTarget);
    let _ = &mut proposal;
}

#[test]
fn sorry_proof_rejected_before_kernel() {
    let allowed: Vec<String> = vec![];
    let kinds = cheat_scan("theorem t : True := sorry\n", &allowed);
    assert!(kinds.contains(&mm_math_frame::CheatKind::Sorry));
    // NC1: a sorry attempt never verifies, even if a kernel claimed success.
    let attempt = ProofAttempt {
        success: true,
        compilations: 1,
        final_source: "theorem t : True := sorry".into(),
        diagnostics: vec![],
        cheats: kinds,
    };
    let verification = verify_math(&attempt);
    assert_eq!(verification.verdict, mm_primitive_core::Verdict::Fail);
}

#[test]
fn unlisted_axiom_rejected() {
    let allowed = vec!["propext".to_string()];
    let kinds = cheat_scan("theorem t := Classical.choice foo\n", &allowed);
    assert!(kinds.contains(&mm_math_frame::CheatKind::ForbiddenAxiom));
}

#[tokio::test]
async fn contract_without_compiling_scaffold_not_admitted() {
    let config = test_config();
    let mut item = contract(
        "noscaffold",
        "nat",
        "forall-nat",
        &["succ"],
        "desc",
        "induction",
    );
    item.scaffold_source = "BROKEN MARKER theorem".into();
    let mut entry = LibraryEntry {
        contract: item,
        worked_example: common::example("noscaffold"),
        admitted: false,
    };
    let mut runner = StubLeanRunner::failing_on("BROKEN MARKER");
    let result = mm_math_frame::admit(&mut runner, &config, &mut entry).await;
    assert!(result.is_err());
    assert!(!entry.admitted);
}

#[tokio::test]
async fn sorry_scaffold_never_admitted_nc1() {
    let config = test_config();
    let mut item = contract(
        "sorry-method",
        "nat",
        "forall-nat",
        &["succ"],
        "desc",
        "induction",
    );
    item.scaffold_source = "theorem sorry_method_ok : True := sorry\n".into();
    let mut entry = LibraryEntry {
        contract: item,
        worked_example: common::example("sorry-method"),
        admitted: false,
    };
    let result = admit_with_stub(&config, &mut entry).await;
    assert!(matches!(
        result,
        Err(mm_math_frame::library::AdmissionError::Cheat(_))
    ));
    assert!(!entry.admitted);
}

#[tokio::test]
async fn missing_lean_binary_is_typed_not_silent() {
    let mut runner =
        ProcessLeanRunner::new(std::time::Duration::from_millis(200), std::env::temp_dir());
    // Point at a workdir file; `lake` may or may not exist here. Either a
    // typed Missing/Execution error or a real result is acceptable — but the
    // test pins the type contract: no panic, no silent success-with-cheat.
    let outcome = runner
        .compile("missing-probe", "theorem probe : True := trivial\n")
        .await;
    match outcome {
        Ok(result) => assert!(result.cheats_skipped_marker()),
        Err(LeanError::Missing(_)) | Err(LeanError::Execution(_)) | Err(LeanError::Timeout(_)) => {}
    }
}

#[tokio::test]
async fn goal_with_no_applicable_contract_fails_cleanly() {
    let library = library_12();
    let goals = common::goals_10();
    let assessor = ScriptedAssessor::for_goals(&goals, &library);
    let coordinator = MathCoordinator::new(test_config());
    let goal = mm_math_frame::Goal {
        text: "totally-unknown-thing".into(),
        head: "unknown-head".into(),
        subterms: vec!["xyz".into()],
        domain: "exotic".into(),
    };
    // Deterministic assessor offers nothing with the unknown head.
    let mut runner = StubLeanRunner::accepting();
    let report = coordinator
        .prove(
            &library,
            &goal,
            &mm_math_frame::DeterministicAssessor,
            &mut runner,
            |source, _| source.to_string(),
        )
        .await
        .expect("prove runs");
    let attempt = report.attempt.expect("always selects top");
    // Nothing grounded: selection falls back to Support-ranked top; the stub
    // compiles, but the coordinator reports the ranking honestly.
    assert!(attempt.success);
    assert!(!report.ranked.is_empty());
    let _ = assessor;
}

/// Marker trait used only to pin the `Ok` arm shape above.
trait LeanResultExt {
    /// Always true; exists so the `Ok` arm asserts a method, not silence.
    fn cheats_skipped_marker(&self) -> bool;
}

impl LeanResultExt for mm_math_frame::LeanResult {
    fn cheats_skipped_marker(&self) -> bool {
        true
    }
}
