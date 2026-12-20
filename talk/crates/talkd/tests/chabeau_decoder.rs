//! Compatibility test: facade SSE bytes decode with Chabeau's OpenAI decoder.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chabeau::api::adapters::AdapterKind;
use chabeau::api::neutral::StreamEvent;
use chabeau::core::chat_stream::{SimpleSseFramer, SseFrame, SseFramer};
use http_body_util::BodyExt;
use serde_json::json;
use talkd::router;
use tower::ServiceExt;

use common::{sse_data_payloads, start_fake, test_state, FakeStep};

#[tokio::test]
async fn recorded_facade_stream_decodes_with_chabeau() {
    let fake = start_fake(vec![FakeStep::Text {
        parts: vec!["Hel".into(), "lo, ".into(), "world!".into()],
    }])
    .await;
    let (_dir, state) = test_state(&fake.url);
    let app = router(state);
    let body = json!({
        "model": "talk",
        "stream": true,
        "messages": [{"role": "user", "content": "Say hello."}]
    });
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/chat/completions")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let payloads = sse_data_payloads(&bytes);
    assert_eq!(payloads.last().map(String::as_str), Some("[DONE]"));

    // Feed the recorded body in small chunks, not aligned to frames.
    let mut framer = SimpleSseFramer::new();
    let mut decoder = AdapterKind::OpenaiChatCompletions.stream_decoder();
    let mut text = String::new();
    let mut completed = false;
    let mut usage_seen = false;
    let mut handle_frame = |frame: SseFrame, text: &mut String, completed: &mut bool, usage_seen: &mut bool| {
        if let SseFrame::Data(payload) = frame {
            for event in decoder.decode_event(&payload) {
                match event {
                    StreamEvent::TextDelta(delta) => text.push_str(&delta),
                    StreamEvent::Usage(_) => *usage_seen = true,
                    StreamEvent::Completed { .. } => *completed = true,
                    StreamEvent::Failed(error) => panic!("facade stream failed: {error:?}"),
                    _ => {}
                }
            }
        }
    };
    for chunk in bytes.chunks(7) {
        for frame in framer.push(chunk) {
            handle_frame(frame, &mut text, &mut completed, &mut usage_seen);
        }
    }
    for frame in framer.finish() {
        handle_frame(frame, &mut text, &mut completed, &mut usage_seen);
    }
    assert_eq!(text, "Hello, world!");
    assert!(completed, "Chabeau sees the final [DONE] frame");
    assert!(usage_seen, "Chabeau decodes the usage chunk");
    fake.shutdown();
}
