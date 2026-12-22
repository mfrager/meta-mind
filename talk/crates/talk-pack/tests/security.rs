//! Phase 8 security: host isolation, protected paths, injection, secrets.

mod common;

use std::sync::Arc;

use serde_json::json;
use talk_pack::config::FramesConfig;
use talk_pack::runtime::{EnvironmentFiles, LsInfoOptions, ToolsExecute};
use talk_pack::{
    BashTools, DataService, FrameService, FramesManage, RdfStore, TalkError, VfsFiles,
};

fn bash_tools() -> (Arc<RdfStore>, Arc<DataService>, Arc<VfsFiles>, BashTools) {
    let (rdf, service) = common::open_raw(Some(common::PROMPT));
    let service = Arc::new(service);
    assert!(common::set(&service, "user.name", "Ada").ok);
    let files = Arc::new(
        VfsFiles::with_data(rdf.clone(), rdf.clone(), service.clone()).unwrap(),
    );
    let tools = BashTools::new(files.clone(), 8192);
    (rdf, service, files, tools)
}

#[test]
fn no_host_access() {
    let (_rdf, service, files, tools) = bash_tools();
    let denied = [
        "cat /etc/passwd",
        "cat /home/user/.ssh/id_rsa",
        "cat /proc/self/environ",
        "cat /user/../etc/passwd",
        "cat /user/../../etc/passwd",
        "cat /user/name.txt; ls /",
        "cat /user/name.txt && ls /",
        "cat /user/name.txt | cat",
        "cat /user/$(id)",
        "cat /user/`id`",
        "echo $HOME",
        "cd /user",
        "bash -c id",
        "sh -c 'id'",
        "python3 -c 'print(1)'",
        "curl http://example.com",
        "wget http://example.com",
        "nc 127.0.0.1 80",
        "echo hacked > /user/name.txt",
        "rm /user/name.txt",
        "mv /user/name.txt /user/other.txt",
        "cp /user/name.txt /user/other.txt",
        "mkdir /projects/new",
        "touch /projects/new",
    ];
    for command in denied {
        let result = tools.execute(
            "bash",
            &json!({"command": command}).to_string(),
            None,
        );
        assert!(!result.ok, "{command} must be denied: {}", result.stdout);
    }
    assert_eq!(common::value(&service, "user.name").as_deref(), Some("Ada"));
    assert_eq!(
        files.read("/user/name.txt").unwrap(),
        b"The user's name is: Ada"
    );

    // Host paths and symlink-like traversal cannot be read through the VFS.
    for path in [
        "/etc/passwd",
        "/user/../etc/passwd",
        "/user/../../etc/passwd",
        "/tmp/secret",
        "/proc/self/environ",
    ] {
        assert!(files.read(path).is_err(), "{path} must be denied");
    }

    // RDF queries cannot write, construct graphs, or call services.
    for query in [
        "CONSTRUCT { ?s ?p ?o } WHERE { ?s ?p ?o }",
        "INSERT DATA { <urn:x> <urn:y> <urn:z> }",
        "SELECT * WHERE { SERVICE <http://example.com> { ?s ?p ?o } }",
        "DELETE WHERE { ?s ?p ?o }",
    ] {
        assert!(
            files.rdf_query(query).is_err(),
            "{query} must be denied"
        );
    }
}

#[test]
fn protected_data_not_exposed() {
    let (_rdf, service, files, tools) = bash_tools();
    for path in [
        "runtime.session",
        "runtime.diagnostics.raw",
        "process.active",
        "scheduler.entries",
        "conversation.history",
        "conversation.frames",
        "identity.role",
    ] {
        let result = common::set(&service, path, "hidden");
        assert!(!result.ok, "{path} must be protected");
        assert!(
            result
                .error
                .unwrap_or_default()
                .to_lowercase()
                .contains("protected")
                || common::value(&service, path).is_none(),
            "{path} must stay unchanged"
        );
    }
    // Protected RDF metadata never appears in the VFS listing or query output.
    let listing = files
        .lsinfo("/", &LsInfoOptions::default())
        .unwrap();
    assert!(!listing.contains("urn:talk:protected"), "{listing}");
    assert!(!listing.contains("protected"), "{listing}");
    let query = files
        .rdf_query("SELECT ?path ?value WHERE { ?node <urn:talk:value> ?value }")
        .unwrap();
    assert!(!query.contains("hidden"), "{query}");
    let denied = tools.execute(
        "bash",
        &json!({"command": "cat /runtime/diagnostics"}).to_string(),
        None,
    );
    assert!(
        !denied.ok,
        "runtime internals must not leak to model tools: {}",
        denied.stdout
    );
}

#[tokio::test]
async fn secrets_not_exposed() {
    const NAME: &str = "TALK_TEST_SECRET_VALUE_7f3";
    let secret = "sk-fake-secret-9a7b6c";
    std::env::set_var(NAME, secret);
    let dir = tempfile::tempdir().unwrap();
    let mut config = common::talk_config(dir.path());
    config.llm.openai.host = "http://127.0.0.1:1".into();
    config.llm.openai.api_key_env = NAME.into();
    let booted = talk_pack::boot(config).expect("boot with fake secret");
    let runtime = booted.runtime.clone();

    let health = format!("{:?}", runtime.health());
    assert!(!health.contains(secret), "{health}");
    let health_json = serde_json::to_string(&json!({
        "model": runtime.health().model,
        "host": runtime.health().host,
    }))
    .unwrap();
    assert!(!health_json.contains(secret), "{health_json}");

    let session = runtime.history.create_session().unwrap();
    let prompt = runtime.prompt.assemble(&session, "Hello.").unwrap();
    let prompt_text = format!("{prompt:?}");
    assert!(!prompt_text.contains(secret), "{prompt_text}");
    let listing = runtime
        .files
        .lsinfo("/", &LsInfoOptions::default())
        .unwrap();
    assert!(!listing.contains(secret), "{listing}");

    let events = runtime
        .agent
        .run_turn(&session, "Trigger a model failure.")
        .await;
    let event_text = format!("{events:?}");
    assert!(!event_text.contains(secret), "{event_text}");
    assert!(!event_text.contains(NAME), "{event_text}");

    let tasks = runtime.tasks.list_tasks("global").unwrap();
    let task_text = format!("{tasks:?}");
    assert!(!task_text.contains(secret), "{task_text}");
    std::env::remove_var(NAME);
}

#[test]
fn strict_frame_failure_reports_persistence() {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let config = FramesConfig {
        strict: true,
        ..FramesConfig::default()
    };
    let service = FrameService::open(rdf.clone(), &config).unwrap();
    let session = "session-strict-secret";
    rdf.fail_next_commit();
    let update = json!({
        "mode": "new_frame",
        "goal": "Plan a trip to Italy",
        "next": "ask:travel_dates"
    })
    .to_string();
    let error = service.apply_update(session, &update).unwrap_err();
    assert!(matches!(error, TalkError::Persistence(_)), "{error:?}");
    let message = error.to_string();
    assert!(message.contains("persistence"), "{message}");
    assert!(service.active_frame_model(session).unwrap().is_none());
    assert!(service
        .last_diagnostic()
        .unwrap()
        .contains("persistence failed"));
}
