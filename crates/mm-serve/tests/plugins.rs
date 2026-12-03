//! Phase 6 live-plugin API: lifecycle, auth, rate limits, read surfaces.
//!
//! The fixture `.so` is the real `modules/identity` build (same pattern as
//! `mm-sharedlib`'s roundtrip: built once into `target/mm-modules-test/`,
//! reused when present). Tests that need no native code use empty temp
//! module dirs. `MM_API_KEY` is assumed unset (the config key then rules).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use mm_agentstream::EventType;
use mm_core::Config;
use mm_llm::ScriptedResponse;
use mm_serve::{router, AppState};
use serde_json::{json, Value};
use tower::ServiceExt;

fn repo_root() -> PathBuf {
    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .expect("git rev-parse");
    assert!(output.status.success());
    PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
}

/// The real `modules/identity` artifact, built once per test process.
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

fn identity_manifest_text() -> String {
    std::fs::read_to_string(repo_root().join("modules/identity/manifest.json")).unwrap()
}

/// A build-output tree: `build_dir/<id>/manifest.json`,
/// `build_dir/<id>/debug/lib<id>.so`, `.build-info.json`.
fn stage_build_outputs(root: &Path, id: &str) {
    let dir = root.join(id);
    std::fs::create_dir_all(dir.join("debug")).unwrap();
    std::fs::write(dir.join("manifest.json"), identity_manifest_text()).unwrap();
    std::fs::copy(identity_lib(), dir.join("debug").join("libidentity.so")).unwrap();
    std::fs::write(
        dir.join(".build-info.json"),
        json!({"id": id, "version": "0.1.0", "abi_version": 1}).to_string(),
    )
    .unwrap();
}

/// A lone install package: directory with `manifest.json` + library.
fn stage_package(root: &Path) -> PathBuf {
    let package = root.join("pkg");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("manifest.json"), identity_manifest_text()).unwrap();
    std::fs::copy(identity_lib(), package.join("libidentity.so")).unwrap();
    package
}

fn test_cfg(dir: &Path) -> Config {
    let mut cfg = Config::for_data_dir(dir);
    cfg.graph.in_memory = true;
    cfg.being.being_name = "Test Being".into();
    cfg.being.user_name = "Test User".into();
    cfg.plugins.dir = dir.join("modules");
    cfg.plugins.build_dir = dir.join("build");
    std::fs::create_dir_all(&cfg.plugins.dir).unwrap();
    std::fs::create_dir_all(&cfg.plugins.build_dir).unwrap();
    cfg
}

fn harness(cfg: Config) -> (Arc<AppState>, axum::Router) {
    let state = Arc::new(AppState::for_test(cfg, vec![ScriptedResponse::text("ok")]).unwrap());
    let app = router(Arc::clone(&state));
    (state, app)
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn json_request(method: &str, uri: String, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn authed(builder: axum::http::request::Builder, token: &str) -> axum::http::request::Builder {
    builder.header(header::AUTHORIZATION, format!("Bearer {token}"))
}

fn operator_actions(state: &AppState) -> Vec<Value> {
    state
        .store
        .events("operator", 1, None)
        .unwrap()
        .into_iter()
        .filter(|event| event.event_type == EventType::InternalAction)
        .map(|event| event.data.clone())
        .collect()
}

#[tokio::test]
async fn plugin_list_is_empty_without_modules() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let response = app
        .oneshot(Request::get("/api/plugins").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await, json!({"plugins": []}));
}

#[tokio::test]
async fn system_status_reports_graph_and_plugin_counts() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let response = app
        .oneshot(
            Request::get("/api/system/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let status = body_json(response).await;
    assert_eq!(status["status"], "ok");
    assert!(status["graph_path"]
        .as_str()
        .unwrap()
        .contains(&dir.path().display().to_string()));
    assert_eq!(status["graph_seeded"], true);
    assert_eq!(status["plugins"]["active"], 0);
    assert_eq!(status["plugins"]["known"], 0);
    assert_eq!(status["plugins"]["abi_version"], 1);
    assert_eq!(status["plugin_ops"], 0);
}

#[tokio::test]
async fn system_capabilities_are_empty_without_modules() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let response = app
        .oneshot(
            Request::get("/api/system/capabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await, json!({"capabilities": []}));
}

#[tokio::test]
async fn openapi_snapshot_lists_every_management_route() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let response = app
        .oneshot(
            Request::get("/api/plugins/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let served = body_json(response).await;
    let file: Value = serde_json::from_str(
        &std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/routes/plugins_openapi.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(served, file, "served openapi.json drifts from the snapshot");
    for path in [
        "/api/plugins",
        "/api/plugins/{id}",
        "/api/plugins/{id}/enable",
        "/api/plugins/{id}/disable",
        "/api/plugins/{id}/reload",
        "/api/plugins/install",
        "/api/plugins/openapi.json",
        "/api/graph/query",
        "/api/context/assemble",
        "/api/topic",
        "/api/system/status",
        "/api/system/capabilities",
    ] {
        assert!(served["paths"].get(path).is_some(), "missing {path}");
    }
}

#[tokio::test]
async fn graph_query_reads_a_known_graph_and_rejects_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/graph/query".into(),
            json!({"graph": "urn:mm:graph:identity"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let page = body_json(response).await;
    assert_eq!(page["graph"], "urn:mm:graph:identity");
    assert!(page["quads"].as_u64().is_some());
    assert!(page["triples"].as_array().unwrap().len() <= 50);

    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/graph/query".into(),
            json!({"graph": "urn:mm:graph:identity", "limit": 1}),
        ))
        .await
        .unwrap();
    assert!(
        body_json(response).await["triples"]
            .as_array()
            .unwrap()
            .len()
            <= 1
    );

    let response = app
        .oneshot(json_request(
            "POST",
            "/api/graph/query".into(),
            json!({"graph": "urn:mm:graph:bogus"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(response).await["code"], "bad_request");
}

#[tokio::test]
async fn context_assemble_and_topic_serve_the_live_graph() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/context/assemble".into(),
            json!({"area": "memory", "operation": "recall", "input": {"purpose": "Check recall"}}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let assembled = body_json(response).await;
    assert!(
        assembled["rdf_xml"]
            .as_str()
            .unwrap()
            .contains("Test Being"),
        "{assembled}"
    );

    let response = app
        .oneshot(Request::get("/api/topic").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await, json!({"topic": null}));
}

#[tokio::test]
async fn enable_disable_round_trip_with_journal() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = test_cfg(dir.path());
    stage_build_outputs(&cfg.plugins.build_dir, "identity");
    let (state, app) = harness(cfg);

    let response = app
        .clone()
        .oneshot(
            Request::post("/api/plugins/identity/enable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let outcome = body_json(response).await;
    assert_eq!(outcome["module"]["id"], "identity");
    assert_eq!(outcome["module"]["state"], "active");
    assert_eq!(outcome["module"]["in_flight"], 0);
    assert!(outcome["module"]["library"]
        .as_str()
        .unwrap()
        .contains("libidentity.so"));
    assert_eq!(outcome["module"]["build"]["abi_version"], 1);
    assert_eq!(outcome["modules"].as_array().unwrap().len(), 1);

    // Capabilities reflect the live module, and the mutation is journaled.
    let response = app
        .clone()
        .oneshot(
            Request::get("/api/system/capabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let capabilities = body_json(response).await;
    assert!(capabilities["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| {
            entry["capability"] == "identity.inspect" && entry["owner"] == "identity"
        }));
    let actions = operator_actions(&state);
    assert!(actions
        .iter()
        .any(|data| data["action"] == "plugins.enable" && data["ok"] == true));

    // plugin_ops counts the mutation.
    let response = app
        .clone()
        .oneshot(
            Request::get("/api/system/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body_json(response).await["plugin_ops"], 1);

    // Enabling again is idempotent (no duplicate journal row).
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/plugins/identity/enable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        operator_actions(&state)
            .iter()
            .filter(|data| data["action"] == "plugins.enable")
            .count(),
        1
    );

    let response = app
        .oneshot(json_request(
            "POST",
            "/api/plugins/identity/disable".into(),
            json!({"confirm": false}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let outcome = body_json(response).await;
    assert_eq!(outcome["module"]["state"], "discovered");
    assert!(!outcome["module"]["capabilities"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn busy_modules_quiesce_with_409_and_retry_after() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = test_cfg(dir.path());
    stage_build_outputs(&cfg.plugins.build_dir, "identity");
    let (state, app) = harness(cfg);
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/plugins/identity/enable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let module = state.plugins.read().await.get_module("identity").unwrap();
    let _hold = module.hold_for_test();
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins/identity/disable".into(),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(response.headers().get("retry-after").unwrap(), "1");
    assert_eq!(body_json(response).await["code"], "busy");
    // Busy reloads keep serving the old library too.
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins/identity/reload".into(),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    drop(_hold);

    let response = app
        .oneshot(json_request(
            "POST",
            "/api/plugins/identity/disable".into(),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn reload_preserves_graph_data() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = test_cfg(dir.path());
    stage_build_outputs(&cfg.plugins.build_dir, "identity");
    let (state, app) = harness(cfg);
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/plugins/identity/enable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let before = state
        .graph
        .read_graph("urn:mm:graph:identity")
        .unwrap()
        .len();
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins/identity/reload".into(),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let outcome = body_json(response).await;
    assert_eq!(outcome["module"]["state"], "active");
    assert_eq!(
        state
            .graph
            .read_graph("urn:mm:graph:identity")
            .unwrap()
            .len(),
        before
    );
    let actions = operator_actions(&state);
    assert!(actions
        .iter()
        .any(|data| data["action"] == "plugins.reload"));
}

#[tokio::test]
async fn install_enable_uninstall_round_trip_with_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let (state, app) = harness(test_cfg(dir.path()));
    let package = stage_package(&dir.path().join("incoming"));

    // Directory install, enabled live.
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins".into(),
            json!({"path": package}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let outcome = body_json(response).await;
    assert_eq!(outcome["module"]["state"], "active");
    assert_eq!(outcome["module"]["staged"], true);
    let staged_manifest = dir
        .path()
        .join("plugins")
        .join("identity")
        .join("manifest.json");
    assert!(staged_manifest.exists());

    // Installing twice is a typed error, not a silent shadow.
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins".into(),
            json!({"path": package}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // Destructive uninstall needs confirm; busy uninstalls quiesce.
    let response = app
        .clone()
        .oneshot(json_request(
            "DELETE",
            "/api/plugins/identity".into(),
            json!({"confirm": false}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let module = state.plugins.read().await.get_module("identity").unwrap();
    let _hold = module.hold_for_test();
    let response = app
        .clone()
        .oneshot(json_request(
            "DELETE",
            "/api/plugins/identity".into(),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(
        staged_manifest.exists(),
        "busy uninstall keeps staged files"
    );
    drop(_hold);

    let response = app
        .clone()
        .oneshot(json_request(
            "DELETE",
            "/api/plugins/identity".into(),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let outcome = body_json(response).await;
    assert_eq!(outcome["was_active"], true);
    assert_eq!(outcome["files_removed"], true);
    assert!(!staged_manifest.exists());

    let response = app
        .clone()
        .oneshot(
            Request::get("/api/plugins/identity")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let actions = operator_actions(&state);
    assert!(actions
        .iter()
        .any(|data| data["action"] == "plugins.install"));
    assert!(actions
        .iter()
        .any(|data| data["action"] == "plugins.uninstall"));
}

#[tokio::test]
async fn lone_file_install_with_inline_manifest_stages_discovered() {
    let dir = tempfile::tempdir().unwrap();
    let (state, app) = harness(test_cfg(dir.path()));
    let manifest: Value = serde_json::from_str(&identity_manifest_text()).unwrap();
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins".into(),
            json!({"path": identity_lib(), "manifest": manifest, "enable": false}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let outcome = body_json(response).await;
    assert_eq!(outcome["module"]["state"], "discovered");
    assert_eq!(outcome["module"]["staged"], true);

    // Enabling loads the staged files live.
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/plugins/identity/enable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await["module"]["state"], "active");

    // Cleanup unloads and removes the staged files.
    let response = app
        .oneshot(json_request(
            "DELETE",
            "/api/plugins/identity".into(),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(!dir.path().join("plugins").join("identity").exists());
    let _ = state;
}

#[tokio::test]
async fn bad_manifest_installs_fail_typed_and_roll_back() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let package = dir.path().join("bad-pkg");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("manifest.json"),
        r#"{"id": "bad", "version": "0.1.0", "abi_version": 999,
            "library": "libbad.so", "capabilities": ["bad.ping"],
            "graphs": ["urn:mm:graph:memory"]}"#,
    )
    .unwrap();
    std::fs::write(package.join("libbad.so"), b"bad").unwrap();
    let response = app
        .oneshot(json_request(
            "POST",
            "/api/plugins".into(),
            json!({"path": package}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(response).await["code"], "bad_request");
    assert!(!dir.path().join("plugins").join("bad").exists());
}

#[tokio::test]
async fn core_modules_require_confirm_and_unknown_ids_404() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    // No native code needed: the confirm gate runs before the loaded check.
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins/capabilities/disable".into(),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(body_json(response).await["code"], "forbidden");

    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins/capabilities/disable".into(),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let response = app
        .oneshot(
            Request::post("/api/plugins/ghost/enable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rebuilds_are_disabled_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let response = app
        .oneshot(json_request(
            "POST",
            "/api/plugins/identity/reload".into(),
            json!({"rebuild": true}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(body_json(response).await["code"], "forbidden");
}

#[tokio::test]
async fn install_alias_and_tolerant_bodies_match_spec() {
    let dir = tempfile::tempdir().unwrap();
    let (state, app) = harness(test_cfg(dir.path()));
    let package = stage_package(&dir.path().join("incoming2"));

    // Canonical plan path POST /api/plugins/install behaves like POST /api/plugins.
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins/install".into(),
            json!({"path": package}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await["module"]["state"], "active");

    // Empty-body disable (no JSON) means confirm:false → succeeds for non-core.
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/plugins/identity/disable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Re-enable, then empty-body reload preserves graph data.
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/plugins/identity/enable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/plugins/identity/reload")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Empty-body uninstall means confirm:false → 403, module stays.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/plugins/identity")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let _ = state;
}

#[tokio::test]
async fn install_rejects_url_and_missing_path_typed() {
    let dir = tempfile::tempdir().unwrap();
    let (_, app) = harness(test_cfg(dir.path()));
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins".into(),
            json!({"url": "https://example.com/pkg.zip"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(body_json(response).await["error"]
        .as_str()
        .unwrap()
        .contains("url installs"));
    let response = app
        .oneshot(json_request("POST", "/api/plugins".into(), json!({})))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn bearer_auth_gates_management_but_not_health() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_cfg(dir.path());
    cfg.api_key = Some("s3cret".into());
    let (_, app) = harness(cfg);

    // Health stays open; management needs the bearer.
    let response = app
        .clone()
        .oneshot(Request::get("/api/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(Request::get("/api/plugins").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(body_json(response).await["code"], "unauthorized");

    let response = app
        .clone()
        .oneshot(
            authed(Request::get("/api/plugins"), "wrong")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .oneshot(
            authed(Request::get("/api/plugins"), "s3cret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn disabled_plugin_api_forbids_management() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_cfg(dir.path());
    cfg.plugin_api_enabled = false;
    let (_, app) = harness(cfg);
    let response = app
        .oneshot(Request::get("/api/plugins").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn management_rate_limit_returns_429_with_retry_after() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = test_cfg(dir.path());
    let state = Arc::new(
        AppState::for_test_with_rate_limit(cfg, vec![ScriptedResponse::text("ok")], 2).unwrap(),
    );
    let app = router(Arc::clone(&state));
    for _ in 0..2 {
        let response = app
            .clone()
            .oneshot(Request::get("/api/plugins").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    let response = app
        .oneshot(Request::get("/api/plugins").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(response.headers().contains_key("retry-after"));
    assert_eq!(body_json(response).await["code"], "rate_limited");
}
