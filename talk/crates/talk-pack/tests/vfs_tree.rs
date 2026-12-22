//! Phase 3 semantic VFS tree: lsinfo, cat/projections, read-only denial,
//! and live data updates.

mod common;

use std::sync::Arc;

use common::{delete, delete_items, open_raw, set, set_items};
use serde_json::json;
use talk_pack::runtime::{DataStore, EnvironmentFiles, LsInfoOptions, ToolsExecute};
use talk_pack::{BashTools, ConversationHistory, DataService, RdfStore, VfsFiles};
use vfs_projection::VfsError;

fn vfs() -> (Arc<RdfStore>, Arc<DataService>, VfsFiles, BashTools) {
    let (rdf, service) = open_raw(Some("You are Talk, a careful helper."));
    let service = Arc::new(service);
    let files = VfsFiles::with_data(rdf.clone(), rdf.clone(), service.clone()).unwrap();
    let tools = BashTools::new(
        Arc::new(VfsFiles::with_data(rdf.clone(), rdf.clone(), service.clone()).unwrap()),
        8192,
    );
    (rdf, service, files, tools)
}

fn bash(tools: &BashTools, command: &str) -> talk_pack::ToolResult {
    tools.execute("bash", &json!({"command": command}).to_string(), None)
}

#[test]
fn vfs_lsinfo_descriptions_and_caps() {
    let (_rdf, service, files, tools) = vfs();
    assert!(set(&service, "projects.language", "Rust").ok);
    assert!(set(&service, "personality.style", "Curious and candid.").ok);

    let root = files
        .lsinfo("/", &LsInfoOptions::default())
        .unwrap();
    assert!(root.contains("user/"), "{root}");
    assert!(root.contains("genome/"), "{root}");
    assert!(root.contains("projects/"), "{root}");
    assert!(root.contains("User identity and personal profile values"), "{root}");
    assert!(root.contains("Read-only view that exposes personality and behavior"), "{root}");
    assert!(!root.contains("urn:talk"), "{root}");

    let projects = files.lsinfo("/projects", &LsInfoOptions::default()).unwrap();
    assert!(projects.contains("language"), "{projects}");

    // Longer descriptions with -l.
    let short = files.lsinfo("/conversation", &LsInfoOptions::default()).unwrap();
    let long = files
        .lsinfo(
            "/conversation",
            &LsInfoOptions {
                long: true,
                ..LsInfoOptions::default()
            },
        )
        .unwrap();
    assert!(long.len() > short.len(), "long={long:?} short={short:?}");
    assert!(long.contains("Inspect only child resources"), "{long}");

    // Recursive listing with bounded depth.
    let recursive = files
        .lsinfo(
            "/",
            &LsInfoOptions {
                recursive: true,
                ..LsInfoOptions::default()
            },
        )
        .unwrap();
    assert!(recursive.contains("user/name.txt"), "{recursive}");
    assert!(recursive.contains("conversation/topic") || recursive.contains("conversation/frames/"), "{recursive}");

    // Entry cap and truncation marker.
    let items: Vec<(String, String)> = (0..70)
        .map(|index| (format!("knowledge.k{index:02}"), format!("value {index}")))
        .collect();
    for chunk in items.chunks(40) {
        let refs: Vec<(&str, &str)> = chunk
            .iter()
            .map(|(path, value)| (path.as_str(), value.as_str()))
            .collect();
        let applied = service.apply(&set_items(&refs)).unwrap();
        assert!(applied.ok, "{:?}", applied.error);
    }
    let capped = files.lsinfo("/knowledge", &LsInfoOptions::default()).unwrap();
    assert!(capped.contains("[listing truncated; use a narrower path]"), "{capped}");
    let lines: Vec<&str> = capped.lines().collect();
    assert!(lines.len() <= 65, "{}", lines.len());

    // Missing paths fail.
    assert!(matches!(
        files.lsinfo("/missing", &LsInfoOptions::default()),
        Err(VfsError::NotFound(_))
    ));

    // lsinfo also works through the bash tool.
    let result = bash(&tools, "lsinfo /projects");
    assert!(result.ok, "{}", result.error);
    assert!(result.stdout.contains("language"), "{}", result.stdout);
}

#[test]
fn vfs_cat_and_projection() {
    let (rdf, service, files, tools) = vfs();
    assert!(set(&service, "user.name", "Ada").ok);
    assert!(set(&service, "personality.style", "Curious and candid.").ok);

    assert_eq!(
        files.read("/user/name").unwrap(),
        b"Ada".to_vec()
    );
    assert_eq!(
        files.read("/user/name.txt").unwrap(),
        b"The user's name is: Ada".to_vec()
    );
    let profile = String::from_utf8(files.read("/user/profile.ttl").unwrap()).unwrap();
    assert!(profile.contains("Ada"), "{profile}");
    assert!(profile.contains("urn:mm:role"), "{profile}");

    // Genome alias exposes personality and behavior values read-only.
    assert_eq!(
        files.read("/genome/style").unwrap(),
        b"Curious and candid.".to_vec()
    );
    let genome = files.lsinfo("/genome", &LsInfoOptions::default()).unwrap();
    assert!(genome.contains("style"), "{genome}");

    // Session transcripts remain readable projections.
    let session = rdf.create_session().unwrap();
    rdf.append_message(&session, "user", "Hello from Ada", None, None)
        .unwrap();
    let transcript_path = format!("/sessions/{session}/transcript.ttl");
    let transcript = String::from_utf8(files.read(&transcript_path).unwrap()).unwrap();
    assert_eq!(transcript, rdf.read_transcript_turtle(&session).unwrap());
    assert!(transcript.contains("Hello from Ada"), "{transcript}");

    // bash cat reads values and projections; cat on a directory fails.
    let cat_value = bash(&tools, "cat /projects");
    assert!(!cat_value.ok);
    assert!(cat_value.error.contains("is a directory"), "{}", cat_value.error);
    let cat_name = bash(&tools, "cat /user/name.txt");
    assert!(cat_name.ok, "{}", cat_name.error);
    assert_eq!(cat_name.stdout, "The user's name is: Ada");
    let rdf_explain = bash(&tools, "rdf explain /user/name.txt");
    assert!(rdf_explain.ok, "{}", rdf_explain.error);
    assert!(rdf_explain.stdout.contains("type: file"), "{}", rdf_explain.stdout);
    let rdf_traverse = bash(&tools, "rdf traverse /user");
    assert!(rdf_traverse.ok, "{}", rdf_traverse.error);
    assert!(rdf_traverse.stdout.contains("child: /user/name"), "{}", rdf_traverse.stdout);
    let rdf_query = bash(
        &tools,
        "rdf query SELECT ?path ?value WHERE { ?node <urn:talk:path> ?path . ?node <urn:talk:value> ?value }",
    );
    assert!(rdf_query.ok, "{}", rdf_query.error);
    assert!(rdf_query.stdout.contains("Ada"), "{}", rdf_query.stdout);
    assert!(!rdf_query.stdout.contains("urn:talk:kind"), "{}", rdf_query.stdout);

    // Traversal and internal metadata are denied.
    assert!(files.read("/../etc/passwd").is_err());
    assert!(files.read("/user/../etc/passwd").is_err());
}

#[test]
fn vfs_writes_are_denied() {
    let (_rdf, service, files, tools) = vfs();
    assert!(set(&service, "user.name", "Ada").ok);

    for error in [
        files.write("/user/name.txt", b"Grace").unwrap_err(),
        files.write("/projects/language", b"Rust").unwrap_err(),
        files.remove("/user/name.txt").unwrap_err(),
        files.rename("/user/name.txt", "/user/other.txt").unwrap_err(),
        files.copy("/user/name.txt", "/user/other.txt").unwrap_err(),
    ] {
        assert!(matches!(error, VfsError::Denied(_)), "{error:?}");
    }
    assert_eq!(files.read("/user/name.txt").unwrap(), b"The user's name is: Ada".to_vec());

    // bash write commands and redirection are denied before execution.
    for command in [
        "echo 'Grace' > /user/name.txt",
        "echo 'Grace' >> /user/name.txt",
        "mkdir /projects/new",
        "touch /projects/language",
        "rm /user/name.txt",
        "mv /user/name.txt /user/other.txt",
        "cp /user/name.txt /user/other.txt",
    ] {
        let result = bash(&tools, command);
        assert!(!result.ok, "{command}");
        assert!(result.error.contains("denied"), "{command}: {}", result.error);
    }
    assert_eq!(
        service
            .get(&talk_pack::DataPath::new("user.name"))
            .unwrap()
            .unwrap()
            .value,
        "Ada"
    );
    assert_eq!(files.read("/user/name.txt").unwrap(), b"The user's name is: Ada".to_vec());
}

#[test]
fn vfs_data_changes_are_visible() {
    let (_rdf, service, files, _tools) = vfs();
    let listed = files.list("/projects").unwrap();
    assert!(listed.is_empty(), "{listed:?}");

    assert!(set(&service, "projects.language", "Rust").ok);
    assert!(files.list("/projects").unwrap().contains(&"language".to_string()));
    assert_eq!(files.read("/projects/language").unwrap(), b"Rust".to_vec());
    let stat = files.stat("/projects/language").unwrap();
    assert!(!stat.is_dir);
    assert_eq!(stat.size, 4);

    // Updates and deletes reflect on the next read.
    let updated = service
        .apply(&set_items(&[("projects.language", "RDF")]))
        .unwrap();
    assert!(updated.ok);
    assert_eq!(files.read("/projects/language").unwrap(), b"RDF".to_vec());
    let removed = service.apply(&delete_items(&["projects.language"])).unwrap();
    assert!(removed.ok);
    assert!(matches!(
        files.read("/projects/language"),
        Err(VfsError::NotFound(_))
    ));
    assert!(!files.list("/projects").unwrap().contains(&"language".to_string()));
    // Deleting a root value path leaves the data directory intact.
    assert!(delete(&service, "projects.missing").error.is_some());
}
