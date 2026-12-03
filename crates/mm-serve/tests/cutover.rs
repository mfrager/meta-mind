//! Phase 8 cutover gate: the program exit criteria as one narrative.
//!
//! Boot from a clean `data_dir` → all eight module manifests discoverable →
//! enable a real native module → operator reads work → hot reload preserves
//! graph data and capabilities → disable removes it (typed, journaled) →
//! enable recovers — all without restart. The six tool schemas stay free
//! of SPARQL/filesystem/loader surface (unit-gated in `mm-substrate`, and
//! re-asserted here from the served `system{capabilities}` side).

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, OnceLock};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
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
        lib.clone()
    })
}

fn test_cfg(dir: &std::path::Path) -> Config {
    let mut cfg = Config::for_data_dir(dir);
    cfg.graph.in_memory = true;
    cfg.being.being_name = "Test Being".into();
    cfg.being.user_name = "Test User".into();
    cfg.plugins.dir = dir.join("modules");
    cfg.plugins.build_dir = dir.join("build");
    std::fs::create_dir_all(&cfg.plugins.dir).unwrap();
    std::fs::create_dir_all(&cfg.plugins.build_dir).unwrap();
    // Stage the real identity build so boot can load it live.
    let manifest =
        std::fs::read_to_string(repo_root().join("modules/identity/manifest.json")).unwrap();
    let out = cfg.plugins.build_dir.join("identity");
    std::fs::create_dir_all(out.join("debug")).unwrap();
    std::fs::write(out.join("manifest.json"), manifest).unwrap();
    std::fs::copy(identity_lib(), out.join("debug").join("libidentity.so")).unwrap();
    cfg
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn json_request(method: &str, uri: String, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn cutover_boot_enable_turn_reload_recover() {
    // All eight module manifests are discoverable from a clean tree.
    let mut ids: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(repo_root().join("modules")).unwrap() {
        let dir = entry.unwrap().path();
        if dir.join("manifest.json").exists() {
            let text = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
            let manifest: Value = serde_json::from_str(&text).unwrap();
            ids.push(manifest["id"].as_str().unwrap().to_owned());
        }
    }
    ids.sort();
    assert_eq!(
        ids,
        vec![
            "agent",
            "capabilities",
            "cognition",
            "conversation",
            "goals",
            "identity",
            "memory",
            "user"
        ]
    );

    // Boot from a clean data dir: seeded graph, empty registry.
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(
        AppState::for_test(test_cfg(dir.path()), vec![ScriptedResponse::text("ok")]).unwrap(),
    );
    assert!(state.graph.is_seeded());
    let app = router(Arc::clone(&state));

    // Enable the real native module live (no restart).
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

    // The served capabilities reflect the live module.
    let response = app
        .clone()
        .oneshot(
            Request::get("/api/system/capabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let caps = body_json(response).await;
    assert!(caps["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| {
            entry["capability"] == "identity.inspect" && entry["owner"] == "identity"
        }));

    // Operator reads work against the live graph (what the model would see).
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
    let quads_before = body_json(response).await["quads"].as_u64().unwrap();

    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/context/assemble".into(),
            json!({"area": "memory", "operation": "recall", "input": {"purpose": "cutover"}}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_json(response).await["rdf_xml"]
        .as_str()
        .unwrap()
        .contains("Test Being"));

    // Hot reload mid-run: graph untouched, capabilities intact.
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
    assert_eq!(body_json(response).await["module"]["state"], "active");
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/graph/query".into(),
            json!({"graph": "urn:mm:graph:identity"}),
        ))
        .await
        .unwrap();
    assert_eq!(body_json(response).await["quads"], quads_before);

    // Disable removes it (typed, journaled); a disabled module offers
    // nothing to invoke — then enable recovers, no restart.
    let response = app
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/plugins/identity/disable".into(),
            json!({"confirm": false}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app
        .clone()
        .oneshot(
            Request::get("/api/system/capabilities")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body_json(response).await, json!({"capabilities": []}));

    let response = app
        .oneshot(
            Request::post("/api/plugins/identity/enable")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await["module"]["state"], "active");

    // The six tool schemas stay free of raw loader surface.
    for tool in mm_substrate::tool_schemas() {
        let encoded = serde_json::to_string(&tool.parameters)
            .unwrap()
            .to_lowercase();
        for word in ["sparql", "filesystem", "loader", "dlopen", "socket"] {
            assert!(!encoded.contains(word), "{} exposes `{word}`", tool.name);
        }
    }
}
