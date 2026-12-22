//! Phase 4 context compaction: thresholds, tool pairs, latest user and errors.

use std::sync::Arc;

use talk_pack::config::ContextConfig;
use talk_pack::context::ContextService;
use talk_pack::runtime::{ContextManage, ConversationHistory};
use talk_pack::{DataSettings, DataService, RdfStore};

fn config(ccr_path: &std::path::Path) -> ContextConfig {
    ContextConfig {
        enabled: true,
        window_tokens: 1000,
        output_reserve: 100,
        safety_margin: 0.0,
        compact_at: 50,
        compact_target: 30,
        hard_limit: 90,
        recent_turns: 2,
        reversible: true,
        ccr_path: ccr_path.to_path_buf(),
        ..ContextConfig::default()
    }
}

fn service(_dir: &std::path::Path, cfg: &ContextConfig) -> Arc<ContextService> {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let _data = DataService::open(rdf.clone(), DataSettings::default(), None).unwrap();
    rdf.ensure_session("session").unwrap();
    Arc::new(ContextService::open(rdf.clone(), rdf, cfg, "test-model", None).unwrap())
}

#[tokio::test]
async fn context_compaction_at_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir.path().join("ccr.sqlite"));
    let service = service(dir.path(), &cfg);

    for index in 0..12 {
        let role = if index % 2 == 0 { "user" } else { "assistant" };
        let content = format!("message {index:02} {}", "context detail ".repeat(14));
        service
            .push_message("session", role, &content, None, None)
            .await
            .unwrap();
    }
    let before = service.token_count("session").unwrap();
    assert!(
        before >= service.budget().compact_at_tokens,
        "fixture must cross compact_at: {before}"
    );
    assert!(before < service.budget().hard_limit_tokens);

    service.compact("session").await.unwrap();
    let after = service.token_count("session").unwrap();
    assert!(
        after <= service.budget().compact_target_tokens,
        "after {after}, target {}",
        service.budget().compact_target_tokens
    );
    assert!(after < before);
    assert!(!service.folds().unwrap().is_empty());
}

#[tokio::test]
async fn context_tool_pair_integrity() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir.path().join("ccr.sqlite"));
    let service = service(dir.path(), &cfg);

    service
        .push_message("session", "user", "old question", None, None)
        .await
        .unwrap();
    service
        .push_message("session", "assistant", "running a tool", None, None)
        .await
        .unwrap();
    service
        .push_message(
            "session",
            "tool",
            &format!("{{\"ok\":true,\"stdout\":\"{}\"}}", "result ".repeat(80)),
            Some("call-1"),
            Some("bash"),
        )
        .await
        .unwrap();
    service
        .push_message(
            "session",
            "tool",
            "{\"ok\":false,\"error\":\"permission denied\"}",
            Some("call-2"),
            Some("bash"),
        )
        .await
        .unwrap();
    for index in 0..8 {
        let role = if index % 2 == 0 { "user" } else { "assistant" };
        let content = format!("turn {index} {}", "filler text ".repeat(16));
        service
            .push_message("session", role, &content, None, None)
            .await
            .unwrap();
    }
    service
        .push_message("session", "user", "latest request", None, None)
        .await
        .unwrap();

    service.compact("session").await.unwrap();
    let messages = service.messages("session").unwrap();
    assert!(
        messages.iter().any(|message| message.content == "latest request"),
        "latest user message must survive"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.role == "tool" && message.content.contains("permission denied")),
        "tool errors must survive"
    );
    // Never leave a tool result without a preceding assistant call message.
    let mut previous_non_tool = "user";
    for message in &messages {
        if message.role == "tool" {
            assert_eq!(
                previous_non_tool, "assistant",
                "orphan tool result: {message:?}"
            );
        } else {
            previous_non_tool = message.role.as_str();
        }
    }
    // Paired tool call ids remain attached to tool results.
    assert!(messages
        .iter()
        .filter(|message| message.role == "tool")
        .all(|message| message.tool_call_id.is_some()));
}
