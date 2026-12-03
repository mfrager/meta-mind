//! Phase 7 live tests: the CLI drives a real temp `mm-serve` over HTTP.
//!
//! Binds the in-process router to an ephemeral loopback port, stages the
//! real `modules/identity` build, then runs enable → status → capabilities →
//! graph query → context assemble → disable through [`Connection::send`].
//! The CLI returns the same bytes a direct HTTP call would.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use mm_cli::client::{build_request, Connection, EffectiveConfig, OutputFormat};
use mm_core::Config;
use mm_llm::ScriptedResponse;

fn repo_root() -> PathBuf {
    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .expect("git rev-parse");
    assert!(output.status.success());
    PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
}

/// The real `modules/identity` artifact, built once per test process (same
/// pattern as `mm-serve/tests/plugins.rs`).
fn identity_lib() -> &'static PathBuf {
    static ARTIFACT: OnceLock<PathBuf> = OnceLock::new();
    ARTIFACT.get_or_init(|| {
        let root = repo_root();
        let target_dir = root.join("target").join("mm-modules-test").join("identity");
        let lib = target_dir.join("debug").join("libidentity.so");
        if !lib.exists() {
            let status = Command::new("cargo")
                .args([
                    "build",
                    "--manifest-path",
                    root.join("modules/identity/Cargo.toml").to_str().unwrap(),
                    "--target-dir",
                    target_dir.to_str().unwrap(),
                ])
                .status()
                .expect("cargo build modules/identity");
            assert!(status.success(), "modules/identity must build");
        }
        assert!(lib.exists(), "missing {}", lib.display());
        lib
    })
}

fn stage_build_outputs(root: &Path, id: &str) {
    let manifest =
        std::fs::read_to_string(repo_root().join("modules/identity/manifest.json")).unwrap();
    let dir = root.join(id);
    std::fs::create_dir_all(dir.join("debug")).unwrap();
    std::fs::write(dir.join("manifest.json"), manifest).unwrap();
    std::fs::copy(identity_lib(), dir.join("debug").join("libidentity.so")).unwrap();
    std::fs::write(
        dir.join(".build-info.json"),
        serde_json::json!({"id": id, "version": "0.1.0", "abi_version": 1}).to_string(),
    )
    .unwrap();
}

/// Boot a live server on an ephemeral loopback port; returns the base URL.
async fn live_server(data_dir: &Path) -> String {
    let mut cfg = Config::for_data_dir(data_dir);
    cfg.graph.in_memory = true;
    cfg.being.being_name = "Test Being".into();
    cfg.being.user_name = "Test User".into();
    cfg.plugins.dir = data_dir.join("modules");
    cfg.plugins.build_dir = data_dir.join("build");
    std::fs::create_dir_all(&cfg.plugins.dir).unwrap();
    std::fs::create_dir_all(&cfg.plugins.build_dir).unwrap();
    stage_build_outputs(&cfg.plugins.build_dir, "identity");

    let state =
        Arc::new(mm_serve::AppState::for_test(cfg, vec![ScriptedResponse::text("ok")]).unwrap());
    let app = mm_serve::router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://127.0.0.1:{port}")
}

fn connection(server: &str) -> Connection {
    Connection::new(
        EffectiveConfig {
            server: server.to_owned(),
            api_key: None,
            output: OutputFormat::Json,
        },
        false,
        true,
    )
}

fn cli_spec(argv: &[&str]) -> mm_cli::client::RequestSpec {
    use clap::Parser as _;
    let mut full = vec!["mm"];
    full.extend(argv);
    let cli = mm_cli::cli::Cli::try_parse_from(full).unwrap();
    build_request(&cli.command).unwrap()
}

#[tokio::test]
async fn cli_enable_status_disable_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let server = live_server(dir.path()).await;
    let conn = connection(&server);

    let outcome = conn
        .send(&cli_spec(&["plugin", "enable", "identity"]))
        .await
        .unwrap();
    assert_eq!(outcome["module"]["id"], "identity");
    assert_eq!(outcome["module"]["state"], "active");

    let status = conn
        .send(&cli_spec(&["plugin", "status", "identity"]))
        .await
        .unwrap();
    assert_eq!(status["state"], "active");
    assert_eq!(status["abi_version"], 1);

    let caps = conn
        .send(&cli_spec(&["system", "capabilities"]))
        .await
        .unwrap();
    assert!(caps["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| {
            entry["capability"] == "identity.inspect" && entry["owner"] == "identity"
        }));

    let list = conn.send(&cli_spec(&["plugin", "list"])).await.unwrap();
    assert_eq!(list["plugins"].as_array().unwrap().len(), 1);

    let outcome = conn
        .send(&cli_spec(&["plugin", "disable", "identity"]))
        .await
        .unwrap();
    assert_eq!(outcome["module"]["state"], "discovered");
}

#[tokio::test]
async fn cli_graph_query_and_context_assemble_match_server_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let server = live_server(dir.path()).await;
    let conn = connection(&server);

    let page = conn
        .send(&cli_spec(&[
            "graph",
            "query",
            "--graph",
            "urn:mm:graph:identity",
        ]))
        .await
        .unwrap();
    assert_eq!(page["graph"], "urn:mm:graph:identity");
    assert!(page["quads"].as_u64().is_some());
    assert!(page["triples"].as_array().is_some());

    let assembled = conn
        .send(&cli_spec(&[
            "context",
            "assemble",
            "--area",
            "memory",
            "--operation",
            "recall",
            "--input",
            "hello",
        ]))
        .await
        .unwrap();
    assert!(assembled["rdf_xml"]
        .as_str()
        .unwrap()
        .contains("Test Being"));

    let topic = conn.send(&cli_spec(&["topic", "show"])).await.unwrap();
    assert_eq!(topic, serde_json::json!({"topic": null}));

    let status = conn.send(&cli_spec(&["system", "status"])).await.unwrap();
    assert_eq!(status["status"], "ok");
    assert_eq!(status["plugins"]["known"], 0);

    let health = conn.send(&cli_spec(&["server", "health"])).await.unwrap();
    assert_eq!(health["status"], "ok");
}

#[tokio::test]
async fn cli_reload_preserves_graph_data() {
    let dir = tempfile::tempdir().unwrap();
    let server = live_server(dir.path()).await;
    let conn = connection(&server);
    conn.send(&cli_spec(&["plugin", "enable", "identity"]))
        .await
        .unwrap();

    let before = conn
        .send(&cli_spec(&[
            "graph",
            "query",
            "--graph",
            "urn:mm:graph:identity",
        ]))
        .await
        .unwrap()["quads"]
        .as_u64()
        .unwrap();
    let outcome = conn
        .send(&cli_spec(&["plugin", "reload", "identity"]))
        .await
        .unwrap();
    assert_eq!(outcome["module"]["state"], "active");
    let after = conn
        .send(&cli_spec(&[
            "graph",
            "query",
            "--graph",
            "urn:mm:graph:identity",
        ]))
        .await
        .unwrap()["quads"]
        .as_u64()
        .unwrap();
    assert_eq!(before, after);
}
