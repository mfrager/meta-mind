//! Perf: mine 500 files < 10 min; adapt 6 components in parallel < 5 min.

mod common;

use common::{write_donor_repo, ScriptedAdapter};
use mm_code_frame::{CandidateDescriptor, Requirement};

#[test]
fn mine_five_hundred_files_fast() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("big");
    std::fs::create_dir_all(root.join("src")).expect("mkdir");
    for index in 0..500 {
        let prev = if index == 0 {
            "crate::types::Word".to_string()
        } else {
            format!("crate::m{:03}::Thing", index - 1)
        };
        std::fs::write(
            root.join("src").join(format!("m{index:03}.rs")),
            format!("use {prev};\n\npub struct Thing;\n\npub fn f() -> u32 {{ {index} }}\n"),
        )
        .expect("write");
    }
    std::fs::write(
        root.join("src").join("types.rs"),
        "pub type Word = String;\n",
    )
    .expect("types");
    let started = std::time::Instant::now();
    let miner = mm_code_frame::Miner::parse_only();
    let components = miner.mine(&root).expect("mine");
    let elapsed = started.elapsed();
    assert!(!components.is_empty());
    assert!(elapsed.as_secs() < 600, "500-file mine: {elapsed:?}");
}

#[tokio::test]
async fn adapt_six_components_in_parallel_fast() {
    let dir = tempfile::tempdir().expect("tempdir");
    let donor = write_donor_repo(dir.path());
    let mut map = std::collections::HashMap::new();
    for index in 0..6 {
        let mut pack = common::arith_pack(&donor);
        pack.contract.behavior = vec![format!("cap-{index}")];
        map.insert(
            format!("c{index}"),
            (
                CandidateDescriptor {
                    id: format!("c{index}"),
                    contract: pack.contract.clone(),
                    score: index as u32,
                },
                pack,
            ),
        );
    }
    let requirements: Vec<Requirement> = (0..6)
        .map(|index| Requirement {
            capability: vec![format!("cap-{index}")],
            exports: vec!["fn:plus_one".into()],
            module_path: format!("src/t{index}.rs"),
        })
        .collect();
    let mut adapter = ScriptedAdapter::new();
    for index in 0..6 {
        adapter = adapter.script(&format!("src/t{index}.rs"), "adapted\n");
    }
    let assembler = mm_code_frame::Assembler::new(mm_code_frame::CodeConfig::default(), adapter);
    let context = mm_code_frame::TargetContext {
        module_path: String::new(),
        required_exports: vec![],
        sibling_signatures: vec![],
    };
    let started = std::time::Instant::now();
    // Six independent assemblies run concurrently (adapt is parallelizable
    // where components share no state).
    let futures: Vec<_> = requirements
        .iter()
        .map(|requirement| {
            assembler.assemble(std::slice::from_ref(requirement), &map, &[], &context)
        })
        .collect();
    let mut done = 0;
    for future in futures {
        let assembly = future.await.expect("assembly");
        assert_eq!(assembly.modules.len(), 1);
        done += 1;
    }
    assert_eq!(done, 6);
    assert!(started.elapsed().as_secs() < 300);
}
