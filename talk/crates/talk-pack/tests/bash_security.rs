//! Phase 3 bash security: read commands work; writes, redirection, host paths,
//! and shell injection are denied before execution.

mod common;

use std::sync::Arc;

use common::{open_raw, set};
use serde_json::json;
use talk_pack::runtime::{DataStore, EnvironmentFiles, IdentityService, ToolsExecute};
use talk_pack::{BashTools, DataService, RdfStore, VfsFiles};

fn setup() -> (Arc<DataService>, BashTools, Arc<RdfStore>) {
    let (rdf, service) = open_raw(Some("You are Talk, a careful helper."));
    let service = Arc::new(service);
    assert!(set(&service, "user.name", "Ada").ok);
    assert!(set(&service, "projects.language", "Rust").ok);
    assert!(set(&service, "projects.notes", "line one\nline two\nline three\nline four").ok);
    let files: Arc<dyn EnvironmentFiles> = Arc::new(
        VfsFiles::with_data(rdf.clone(), rdf.clone(), service.clone()).unwrap(),
    );
    let tools = BashTools::new(files, 8192);
    (service, tools, rdf)
}

fn bash(tools: &BashTools, command: &str) -> talk_pack::ToolResult {
    tools.execute("bash", &json!({"command": command}).to_string(), None)
}

#[test]
fn bash_security_read_only() {
    let (service, tools, rdf) = setup();

    // Read commands work.
    for command in [
        "ls /projects",
        "lsinfo /projects",
        "cat /projects/language",
        "cat /user/name.txt",
        "head /projects/notes 2",
        "tail /projects/notes 2",
        "stat /projects/language",
        "find /projects 2",
        "grep Rust /projects",
        "rdf explain /projects/language",
        "rdf traverse /projects",
        "rdf query SELECT ?path ?value WHERE { ?node <urn:talk:value> ?value }",
    ] {
        let result = bash(&tools, command);
        assert!(result.ok, "{command}: {}", result.error);
    }
    let head = bash(&tools, "head /projects/notes 2");
    assert_eq!(head.stdout, "line one\nline two\n");
    let grep = bash(&tools, "grep Rust /projects");
    assert!(grep.stdout.contains("Rust"), "{}", grep.stdout);

    // Writes, redirection, host paths, absolute host paths, and injection are
    // denied before any action runs.
    for command in [
        "echo 'Grace' > /user/name.txt",
        "echo 'Grace' >> /user/name.txt",
        "cat /projects/language > /tmp/out",
        "cat /etc/passwd > /tmp/out",
        "mkdir /projects/new",
        "touch /projects/new",
        "rm /projects/language",
        "mv /projects/language /projects/lang",
        "cp /projects/language /projects/lang",
        "cat /etc/passwd",
        "cat /home/user/.ssh/id_rsa",
        "cat /tmp/secret",
        "cat /proc/self/environ",
        "cat /user/../etc/passwd",
        "cat /user/../../etc/passwd",
        "cat /user/name.txt; ls /",
        "cat /user/name.txt | cat",
        "cat /user/name.txt && ls /",
        "cat /user/$(id)",
        "cat /user/`id`",
        "echo $HOME",
        "cat /user/*",
        "cd /user",
        "bash -c id",
        "sh -c 'id'",
        "python3 -c 'print(1)'",
    ] {
        let result = bash(&tools, command);
        assert!(!result.ok, "{command} must be denied");
        let text = format!("{} {}", result.error, result.stdout);
        assert!(
            text.contains("denied")
                || text.contains("not supported")
                || text.contains("supported"),
            "{command}: {text}"
        );
    }

    // Nothing in persistent data changed.
    assert_eq!(
        service
            .get(&talk_pack::DataPath::new("user.name"))
            .unwrap()
            .unwrap()
            .value,
        "Ada"
    );
    assert_eq!(
        service
            .get(&talk_pack::DataPath::new("projects.language"))
            .unwrap()
            .unwrap()
            .value,
        "Rust"
    );
    assert_eq!(rdf.read_name().unwrap().as_deref(), Some("Ada"));

    // Lock check: the bash path has no host process spawn or interpreter shell.
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools/bash.rs"),
    )
    .unwrap();
    assert!(!source.contains("std::process::Command"), "bash must not spawn a host process");
    assert!(!source.contains("Command::new"), "bash must not spawn a host process");
    assert!(!source.contains("vfs_bashkit"), "bash must not use a shell interpreter");
}
