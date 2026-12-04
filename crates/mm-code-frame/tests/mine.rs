//! Mining: communities, refinement, admission gate.

mod common;

use common::{licensed, unlicensed, write_donor_repo, TOOLCHAIN_ENV};

#[test]
fn communities_group_by_dependency() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let miner = mm_code_frame::Miner::parse_only();
    let components = miner.mine(&donor).expect("mine");
    // arith+words+types share edges; the lone JS file splits off.
    let grouped = components
        .iter()
        .find(|component| component.files.contains(&"src/arith.rs".to_string()))
        .expect("arith");
    assert!(
        grouped.files.contains(&"src/words.rs".to_string()),
        "{grouped:?}"
    );
    assert!(
        grouped.files.contains(&"src/types.rs".to_string()),
        "{grouped:?}"
    );
    assert!(
        components
            .iter()
            .any(|component| component.files == vec!["upper.js".to_string()]),
        "{components:?}"
    );
}

#[test]
fn exports_and_tests_attached() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let miner = mm_code_frame::Miner::parse_only();
    let components = miner.mine(&donor).expect("mine");
    let grouped = components
        .iter()
        .find(|component| component.files.contains(&"src/arith.rs".to_string()))
        .expect("arith");
    assert!(grouped
        .contract
        .exports
        .iter()
        .any(|export| export.contains("plus_one")));
    // Shared helpers are members, not closure edges: the closure only
    // names files outside the community.
    assert!(grouped.files.contains(&"src/types.rs".to_string()));
    assert!(!grouped
        .closure
        .internal
        .contains(&"src/types.rs".to_string()));
}

#[test]
fn unlicensed_candidate_blocked() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let miner = mm_code_frame::Miner::parse_only();
    let components = miner.mine(&donor).expect("mine");
    let grouped = components
        .iter()
        .find(|component| component.files.contains(&"src/arith.rs".to_string()))
        .expect("arith");
    let blocked = futures_blocked(miner.admit(&donor, grouped, unlicensed()));
    assert!(matches!(
        blocked,
        Err(mm_code_frame::MineError::Blocked { .. })
    ));
    let _ = licensed();
}

#[test]
fn incomplete_closure_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let miner = mm_code_frame::Miner::parse_only();
    let mut components = miner.mine(&donor).expect("mine");
    let grouped = components
        .iter_mut()
        .find(|component| component.files.contains(&"src/arith.rs".to_string()))
        .expect("arith");
    grouped.closure.internal.push("src/missing.rs".into());
    let rejected = futures_blocked(miner.admit(&donor, grouped, licensed()));
    assert!(matches!(
        rejected,
        Err(mm_code_frame::MineError::IncompleteClosure { .. })
    ));
}

#[tokio::test]
async fn isolation_check_compiles_closure() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let miner = mm_code_frame::Miner::new(
        TOOLCHAIN_ENV.iter().map(|name| name.to_string()).collect(),
        common::cargo_bin(),
    );
    let components = miner.mine(&donor).expect("mine");
    let grouped = components
        .iter()
        .find(|component| component.files.contains(&"src/arith.rs".to_string()))
        .expect("arith");
    let pack = miner
        .admit(&donor, grouped, licensed())
        .await
        .expect("admit");
    assert!(pack.implementation.contains("plus_one"));
    let links = pack.resource_links();
    assert_eq!(links.len(), 5);
    assert!(links.iter().all(|link| link.hash.len() == 64));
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
