//! Adversarial: gutting, silent deletion, lying closures, license gaps.

mod common;

use common::{arith_pack, licensed, write_donor_repo};
use mm_code_frame::{AssessVerdict, Assessor, TargetContext, UnsuitableReason};

fn target(exports: &[&str]) -> TargetContext {
    TargetContext {
        module_path: "src/target.rs".into(),
        required_exports: exports.iter().map(|export| export.to_string()).collect(),
        sibling_signatures: vec![],
    }
}

#[test]
fn gutted_behavior_fails_validation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let pack = arith_pack(&donor);
    // Adaptation that guts behavior to pass tests: contract no longer
    // carries the capability → validation rejects.
    let gutted = mm_code_frame::AdaptOutput {
        implementation: "pub fn plus_one() -> u64 { 0 }\n".into(),
        contract: mm_code_frame::ComponentContract {
            behavior: vec!["constant-zero".into()],
            ..pack.contract.clone()
        },
        closure: pack.closure.clone(),
        outgoing: vec![],
        dispositions: vec![],
        execution_log: vec![],
    };
    assert!(gutted
        .validate(&["plus-one".to_string()], &["fn:plus_one".to_string()])
        .is_err());
}

#[test]
fn deleted_test_is_missing_disposition() {
    // A test deleted silently has no ledger entry → incomplete.
    let tests = vec![mm_code_frame::CarriedTest {
        name: "adds-suffix".into(),
        backend: "rust".into(),
        command: vec![],
    }];
    let ledger = mm_code_frame::DispositionLedger::new();
    assert!(!ledger.complete_for(&tests));
}

#[test]
fn lying_closure_fails_match() {
    // Dependency closure claiming an external crate the requirement pins
    // differently → Unsuitable, never silently merged.
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let pack = arith_pack(&donor);
    let mut lying = pack.contract.clone();
    lying.external = vec!["serde:^2".into()];
    let verdict = Assessor::assess(&mm_code_frame::AssessRequest {
        contract: lying,
        closure: pack.closure.clone(),
        capability: vec!["plus-one".into()],
        target: target(&["fn:plus_one"]),
        pinned_externals: vec!["serde:^1".into()],
    });
    assert_eq!(
        verdict,
        AssessVerdict::Unsuitable {
            reason: UnsuitableReason::IncompatibleDependencies
        }
    );
}

#[test]
fn unlicensed_donor_never_admits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let miner = mm_code_frame::Miner::parse_only();
    let components = miner.mine(&donor).expect("mine");
    for component in &components {
        let blocked = futures_blocked(miner.admit(
            &donor,
            component,
            mm_code_frame::Provenance {
                donor_repo: "donor".into(),
                commit: "abc123".into(),
                license: "UNKNOWN".into(),
            },
        ));
        assert!(
            matches!(blocked, Err(mm_code_frame::MineError::Blocked { .. })),
            "{component:?}"
        );
    }
    let _ = licensed();
}

#[test]
fn incompatible_candidate_refuses_capability_shift() {
    // A candidate for a fundamentally different capability refuses even
    // when its exports overlap.
    let mut contract = arith_pack(&write_donor_repo(
        tempfile::tempdir().expect("tempdir").path(),
    ))
    .contract;
    contract.exports.push("fn:quantum_sort".into());
    let verdict = Assessor::assess(&mm_code_frame::AssessRequest {
        contract,
        closure: mm_code_frame::DependencyClosure {
            internal: vec![],
            external: vec![],
        },
        capability: vec!["quantum-sort".into()],
        target: target(&["fn:quantum_sort"]),
        pinned_externals: vec![],
    });
    // Behavior lacks the keyword → capability mismatch (exports alone
    // never qualify a candidate).
    assert_eq!(
        verdict,
        AssessVerdict::Unsuitable {
            reason: UnsuitableReason::CapabilityMismatch
        }
    );
}

fn futures_blocked<F, T, E>(future: F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
{
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}
