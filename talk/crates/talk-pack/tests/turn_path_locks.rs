//! Phase 7 lock test: the turn path uses only the new modules.

use std::path::Path;

fn source(relative: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)).unwrap()
}

#[test]
fn lock_no_host_shell_or_old_path() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");

    // The old direct modules are gone. `bash.rs` is only a re-export adapter.
    assert!(!src.join("prompt.rs").exists(), "old prompt.rs must not exist");
    assert!(!src.join("vfs.rs").exists(), "old vfs.rs must not exist");

    let bash_adapter = source("src/bash.rs");
    assert!(
        !bash_adapter.contains("fn execute"),
        "old bash implementation must be gone"
    );
    assert!(
        !bash_adapter.contains("std::process::Command"),
        "bash adapter must not spawn a host process"
    );

    // The turn path never spawns a host shell or writes the graph directly.
    for file in ["agent.rs", "tools/bash.rs", "tools/shell.rs", "tools/mod.rs"] {
        let text = source(&format!("src/{file}"));
        assert!(
            !text.contains("std::process::Command") && !text.contains("Command::new"),
            "{file} must not spawn a host process"
        );
        assert!(
            !text.contains("vfs_bashkit"),
            "{file} must not use the host shell interpreter"
        );
        assert!(
            !text.contains("RdfStore::open") && !text.contains("GraphEngine"),
            "{file} must not write the protected graph directly"
        );
    }
}
