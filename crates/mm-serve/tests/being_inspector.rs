//! Phase 2 inspector contract: status/export snapshots, session isolation,
//! truncation, and SSE framing.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use mm_core::Config;
use mm_llm::ScriptedResponse;
use mm_serve::{router, AppState};
use serde_json::{json, Value};
use tower::ServiceExt;

fn app(dir: &std::path::Path) -> axum::Router {
    let mut cfg = Config::for_data_dir(dir);
    cfg.graph.in_memory = true;
    cfg.being.being_name = "Test Being".into();
    cfg.being.user_name = "Test User".into();
    let state = Arc::new(AppState::for_test(cfg, vec![ScriptedResponse::text("ok")]).unwrap());
    router(state)
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn start_session(app: &axum::Router) -> String {
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/turns")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "hello", "userId": "operator"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    body_json(response).await["sessionId"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn status_reflects_seed_and_session() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let session_id = start_session(&app).await;
    let response = app
        .oneshot(
            Request::get(format!("/api/being/status?sessionId={session_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let status = body_json(response).await;
    assert_eq!(status["sessionId"], session_id);
    assert_eq!(status["graph"]["seeded"], true);
    assert!(status["graph"]["quads"].as_u64().unwrap() >= 7);
    assert!(status["revision"].as_u64().is_some());
}

#[tokio::test]
async fn unknown_session_is_404() {
    let dir = tempfile::tempdir().unwrap();
    let response = app(dir.path())
        .oneshot(
            Request::get("/api/being/status?sessionId=does-not-exist")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn session_isolation_holds() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let first = start_session(&app).await;
    let second = start_session(&app).await;
    assert_ne!(first, second);
    for session_id in [&first, &second] {
        let response = app
            .clone()
            .oneshot(
                Request::get(format!("/api/being/status?sessionId={session_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let status = body_json(response).await;
        assert_eq!(status["sessionId"].as_str().unwrap(), session_id);
    }
}

#[tokio::test]
async fn export_round_trips_through_required_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let response = app
        .oneshot(
            Request::get("/api/graph/export?format=rdf-xml")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let export = body_json(response).await;
    let xml = export["xml"].as_str().unwrap();
    assert!(mm_graph::rdf_xml::has_required_blocks(xml));
    assert_eq!(export["truncated"], false);
}

#[tokio::test]
async fn per_graph_export_renders_triples_only() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let response = app
        .oneshot(
            Request::get("/api/graph/export?format=rdf-xml&graph=urn:mm:graph:identity")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let export = body_json(response).await;
    assert_eq!(export["graph"], "urn:mm:graph:identity");
    let xml = export["xml"].as_str().unwrap();
    assert!(xml.contains("<rdf:Description"), "{xml}");
    assert!(!xml.contains("mm:Statement"), "{xml}");
    assert!(xml.contains("urn:mm:being:self"), "{xml}");
}

#[tokio::test]
async fn graph_list_skips_empty_graphs() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let response = app
        .oneshot(Request::get("/api/graph/list").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let list = body_json(response).await;
    let graphs = list["graphs"].as_array().unwrap();
    assert!(!graphs.is_empty());
    assert!(
        graphs
            .iter()
            .any(|entry| entry["graph"] == "urn:mm:graph:identity"),
        "{list}"
    );
    // Memory starts empty: omitted from the picker.
    assert!(
        !graphs
            .iter()
            .any(|entry| entry["graph"] == "urn:mm:graph:memory"),
        "{list}"
    );
}

#[tokio::test]
async fn unknown_graph_export_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let response = app(dir.path())
        .oneshot(
            Request::get("/api/graph/export?format=rdf-xml&graph=urn:mm:graph:bogus")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn unknown_export_format_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let response = app(dir.path())
        .oneshot(
            Request::get("/api/graph/export?format=turtle")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn being_stream_delivers_a_frame() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let session_id = start_session(&app).await;
    let response = app
        .oneshot(
            Request::get(format!(
                "/api/being/status/stream?sessionId={session_id}&from=0"
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let mut text = String::new();
    for _ in 0..20 {
        let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("SSE frame timed out")
            .expect("SSE body ended")
            .unwrap();
        if let Some(data) = frame.data_ref() {
            text.push_str(std::str::from_utf8(data).unwrap());
        }
        if text.contains("being.status") {
            break;
        }
    }
    assert!(text.contains("being.status"), "{text}");
}

#[tokio::test]
async fn graph_stream_delivers_a_frame() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    let response = app
        .oneshot(
            Request::get("/api/graph/stream?from=0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let mut text = String::new();
    for _ in 0..20 {
        let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("SSE frame timed out")
            .expect("SSE body ended")
            .unwrap();
        if let Some(data) = frame.data_ref() {
            text.push_str(std::str::from_utf8(data).unwrap());
        }
        if text.contains("graph.updated") {
            break;
        }
    }
    assert!(text.contains("graph.updated"), "{text}");
}
