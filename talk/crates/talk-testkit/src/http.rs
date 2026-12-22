//! Raw HTTP helpers for the canonical, native, OpenAI, and VCHP profiles.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// A raw HTTP response used by fixture tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

impl HttpResponse {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| {
            panic!(
                "response body is not JSON ({error}): status={} body={:?}",
                self.status, self.body
            )
        })
    }
}

fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .no_proxy()
        .build()
        .expect("build test http client")
}

/// Send a raw GET request.
pub fn get(base: &str, path: &str) -> HttpResponse {
    try_get(base, path).unwrap_or_else(|| panic!("GET {path} failed"))
}

/// Send a GET request and return None while the server is not accepting yet.
pub fn try_get(base: &str, path: &str) -> Option<HttpResponse> {
    let response = client()
        .get(format!("{base}{path}"))
        .send()
        .ok()?;
    Some(finish(response))
}

/// Send a raw JSON POST request.
pub fn post_json(
    base: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &Value,
) -> HttpResponse {
    let mut builder = client()
        .post(format!("{base}{path}"))
        .header("content-type", "application/json");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = builder
        .body(body.to_string())
        .send()
        .unwrap_or_else(|error| panic!("POST {path} failed: {error}"));
    finish(response)
}

fn finish(response: reqwest::blocking::Response) -> HttpResponse {
    let status = response.status().as_u16();
    let body = response
        .text()
        .unwrap_or_else(|error| panic!("read response body failed: {error}"));
    HttpResponse { status, body }
}

/// GET `/healthz`.
pub fn healthz(base: &str) -> HttpResponse {
    get(base, "/healthz")
}

/// Canonical profile turn on `/v1/chat/completions`.
pub fn canonical_turn(base: &str, request_id: &str, message: &str) -> HttpResponse {
    post_json(
        base,
        "/v1/chat/completions",
        &[("x-talk-protocol", "1")],
        &json!({
            "protocol_version": "1",
            "request_id": request_id,
            "stream": true,
            "messages": [{"role": "user", "content": message}]
        }),
    )
}

/// OpenAI profile turn on `/v1/chat/completions`.
pub fn openai_turn(base: &str, message: &str) -> HttpResponse {
    post_json(
        base,
        "/v1/chat/completions",
        &[],
        &json!({
            "model": "talk",
            "stream": true,
            "messages": [{"role": "user", "content": message}]
        }),
    )
}

/// VCHP profile turn on `/v1/chat/completions`.
pub fn vchp_turn(
    base: &str,
    request_id: &str,
    session_id: &str,
    turn_id: &str,
    message: &str,
) -> HttpResponse {
    post_json(
        base,
        "/v1/chat/completions",
        &[("x-voice-protocol", "1")],
        &json!({
            "protocol_version": "1",
            "request_id": request_id,
            "session_id": session_id,
            "turn_id": turn_id,
            "model": "talk",
            "stream": true,
            "messages": [{"role": "user", "content": message}]
        }),
    )
}

/// Native profile: create a session.
pub fn native_create_session(base: &str) -> HttpResponse {
    post_json(base, "/v1/sessions", &[], &json!({}))
}

/// Native profile: start a turn.
pub fn native_start_turn(base: &str, session_id: &str, message: &str) -> HttpResponse {
    post_json(
        base,
        &format!("/v1/sessions/{session_id}/turns"),
        &[],
        &json!({"message": message}),
    )
}

/// Native profile: read the turn event stream.
pub fn native_events(base: &str, events_url: &str) -> HttpResponse {
    let path = if events_url.starts_with("http://") || events_url.starts_with("https://") {
        let base_trim = base.trim_end_matches('/');
        events_url
            .strip_prefix(base_trim)
            .unwrap_or(events_url)
            .to_string()
    } else {
        events_url.to_string()
    };
    get(base, &path)
}

/// Generate a valid lowercase ULID for request and session IDs.
#[must_use]
pub fn test_ulid() -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghjkmnpqrstvwxyz";
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let mut out = String::with_capacity(26);
    let mut time = millis;
    let mut time_chars = [0u8; 10];
    for slot in (0..10).rev() {
        time_chars[slot] = ALPHABET[(time % 32) as usize];
        time /= 32;
    }
    out.push_str(std::str::from_utf8(&time_chars).expect("ascii"));
    let mut value = serial
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .rotate_left(17)
        ^ millis.rotate_left(7);
    for _ in 0..16 {
        out.push(ALPHABET[(value % 32) as usize] as char);
        value = value.rotate_left(5).wrapping_mul(0x1000_0000_0000_0001_u64.wrapping_add(0x1b));
    }
    out
}
