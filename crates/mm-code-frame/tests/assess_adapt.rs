//! `assess` refusal cases, `adapt` validation, prompt shape.

mod common;

use common::write_donor_repo;
use mm_code_frame::{
    AdaptRequest, AssessRequest, AssessVerdict, Assessor, TargetContext, UnsuitableReason,
};

fn target() -> TargetContext {
    TargetContext {
        module_path: "src/target.rs".into(),
        required_exports: vec!["fn:plus_one".into()],
        sibling_signatures: vec!["fn:helper() -> Word".into()],
    }
}

fn request(capability: &[&str], contract: mm_code_frame::ComponentContract) -> AssessRequest {
    AssessRequest {
        contract,
        closure: mm_code_frame::DependencyClosure {
            internal: vec![],
            external: vec![],
        },
        capability: capability.iter().map(|need| need.to_string()).collect(),
        target: target(),
        pinned_externals: vec![],
    }
}

fn plus_one_contract() -> mm_code_frame::ComponentContract {
    mm_code_frame::ComponentContract {
        exports: vec!["fn:plus_one".into()],
        behavior: vec!["plus-one".into()],
        module_path: "src/arith.rs".into(),
        external: vec![],
    }
}

#[test]
fn suitable_when_capability_contract_and_deps_agree() {
    let verdict = Assessor::assess(&request(&["plus-one"], plus_one_contract()));
    assert_eq!(verdict, AssessVerdict::Suitable);
}

#[test]
fn unsuitable_on_capability_mismatch() {
    let verdict = Assessor::assess(&request(&["quantum-sort"], plus_one_contract()));
    assert_eq!(
        verdict,
        AssessVerdict::Unsuitable {
            reason: UnsuitableReason::CapabilityMismatch
        }
    );
}

#[test]
fn unsuitable_when_contract_unpreservable() {
    let mut contract = plus_one_contract();
    contract.exports = vec!["fn:other".into()];
    let verdict = Assessor::assess(&request(&["plus-one"], contract));
    assert_eq!(
        verdict,
        AssessVerdict::Unsuitable {
            reason: UnsuitableReason::ContractUnpreservable
        }
    );
}

#[test]
fn unsuitable_on_dependency_conflict() {
    let mut contract = plus_one_contract();
    contract.external = vec!["serde:^2".into()];
    let mut assess_request = request(&["plus-one"], contract);
    assess_request.pinned_externals = vec!["serde:^1".into()];
    let verdict = Assessor::assess(&assess_request);
    assert_eq!(
        verdict,
        AssessVerdict::Unsuitable {
            reason: UnsuitableReason::IncompatibleDependencies
        }
    );
}

#[test]
fn adapt_output_validation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let pack = common::arith_pack(&donor);
    let output = mm_code_frame::AdaptOutput {
        implementation: "pub fn plus_one() {}".into(),
        contract: pack.contract.clone(),
        closure: pack.closure.clone(),
        outgoing: vec![],
        dispositions: vec![],
        execution_log: vec![],
    };
    // Valid: capability preserved, required export covered, non-empty.
    output
        .validate(&["plus-one".to_string()], &["fn:plus_one".to_string()])
        .expect("valid");
    // Capability gutting rejected (adversarial: guts behavior to pass).
    let mut gutted = output.clone();
    gutted.contract.behavior = vec!["unrelated".into()];
    assert!(gutted
        .validate(&["plus-one".to_string()], &["fn:plus_one".to_string()])
        .is_err());
    // Dropped required export rejected.
    let mut dropped = output.clone();
    dropped.contract.exports = vec![];
    assert!(dropped
        .validate(&["plus-one".to_string()], &["fn:plus_one".to_string()])
        .is_err());
    // Empty implementation rejected.
    let mut empty = output.clone();
    empty.implementation = "   ".into();
    assert!(empty
        .validate(&["plus-one".to_string()], &["fn:plus_one".to_string()])
        .is_err());
}

#[test]
fn request_schema_is_strict() {
    let config = mm_code_frame::CodeConfig::default();
    assert_eq!(config.retrieve_k, 2);
    assert_eq!(config.revision_rounds_per_module, 5);
    assert_eq!(config.max_context_files, 8);
    assert!(config.require_disposition);
    let good = AdaptRequest {
        requirement: vec!["plus-one".into()],
        target: target(),
        diagnostics: vec![],
        incoming: vec![],
    };
    mm_code_frame::check_request(&good, config.max_context_files).expect("good");
    let empty = AdaptRequest {
        requirement: vec![],
        ..good.clone()
    };
    assert!(mm_code_frame::check_request(&empty, config.max_context_files).is_err());
    let mut big = good.clone();
    big.target.sibling_signatures = (0..9).map(|index| format!("fn:f{index}()")).collect();
    let capped = mm_code_frame::check_request(&big, config.max_context_files);
    assert!(matches!(
        capped,
        Err(mm_code_frame::AdaptError::ContextTooLarge { .. })
    ));
}

#[test]
fn adapt_prompt_never_carries_repo_or_suite() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let pack = common::arith_pack(&donor);
    let request = AdaptRequest {
        requirement: vec!["plus-one".into()],
        target: target(),
        diagnostics: vec!["E0308 in src/target.rs".into()],
        incoming: vec!["consumer needs Word".into()],
    };
    let prompt = mm_code_frame::render_adapt_prompt(&pack, &request);
    assert!(prompt.contains("plus-one"));
    assert!(prompt.contains("src/target.rs"));
    assert!(prompt.contains("E0308 in src/target.rs"));
    assert!(!prompt.contains("global plan"));
    assert!(!prompt.contains("native test suite"));
    insta::assert_snapshot!(prompt, @r###"
    ADAPT the component below for the target module.
    REQUIREMENT: plus-one
    TARGET MODULE: src/target.rs
    REQUIRED EXPORTS: fn:plus_one
    CURRENT CONTRACT: {
      "exports": [
        "fn:plus_one"
      ],
      "behavior": [
        "plus-one"
      ],
      "module_path": "src/arith.rs",
      "external": []
    }
    DIAGNOSTICS: E0308 in src/target.rs
    INCOMING: consumer needs Word
    SIBLING SIGNATURES:
    - fn:helper() -> Word
    CURRENT IMPLEMENTATION:
    use crate::types::Word;

    pub fn plus_one(word: &Word) -> Word {
        format!("{word}+1")
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn adds_suffix() {
            assert_eq!(crate::arith::plus_one(&"a".to_string()), "a+1");
        }
    }
    "###);
}
