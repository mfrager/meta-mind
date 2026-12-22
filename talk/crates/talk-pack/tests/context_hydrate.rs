//! Phase 4 restart hydration from the RDF transcript and fold persistence.

use std::path::Path;
use std::sync::Arc;

use talk_pack::config::ContextConfig;
use talk_pack::context::ContextService;
use talk_pack::runtime::{ContextManage, ConversationHistory};
use talk_pack::{RdfStore, TalkError};

fn small_config(ccr_path: &Path) -> ContextConfig {
    ContextConfig {
        enabled: true,
        window_tokens: 1000,
        output_reserve: 100,
        safety_margin: 0.0,
        compact_at: 50,
        compact_target: 30,
        hard_limit: 90,
        recent_turns: 1,
        reversible: true,
        ccr_path: ccr_path.to_path_buf(),
        ..ContextConfig::default()
    }
}

#[tokio::test]
async fn ogham_hydrates_from_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("graph");
    let ccr = dir.path().join("ccr.sqlite");
    let cfg = small_config(&ccr);

    let session = {
        let rdf = Arc::new(RdfStore::open(&graph).unwrap());
        let session = rdf.create_session().unwrap();
        rdf.append_message(&session, "user", "remember the plan", None, None)
            .unwrap();
        rdf.append_message(&session, "assistant", "I will.", None, None)
            .unwrap();
        rdf.append_message(
            &session,
            "tool",
            "{\"ok\":false,\"error\":\"boom\"}",
            Some("call-1"),
            Some("bash"),
        )
        .unwrap();
        rdf.append_message(&session, "assistant", "I saw an error.", None, None)
            .unwrap();
        session
    };

    let fold_id = {
        let rdf = Arc::new(RdfStore::open(&graph).unwrap());
        let context = ContextService::open(rdf.clone(), rdf, &cfg, "test-model", None).unwrap();
        // First hydration rebuilds the conversation from the RDF transcript.
        context.hydrate(&session).unwrap();
        let hydrated = context.messages(&session).unwrap();
        assert_eq!(
            hydrated.iter().map(|message| message.role.as_str()).collect::<Vec<_>>(),
            vec!["user", "assistant", "tool", "assistant"]
        );
        let tool = &hydrated[2];
        assert_eq!(tool.tool_call_id.as_deref(), Some("call-1"));
        assert_eq!(tool.tool_name.as_deref(), Some("bash"));

        // Repeated hydration adds no duplicate messages.
        context.hydrate(&session).unwrap();
        assert_eq!(context.messages(&session).unwrap().len(), hydrated.len());

        // Create a fold and keep its recall available after restart.
        context
            .push_message(&session, "user", &format!("extra {}", "text ".repeat(250)), None, None)
            .await
            .unwrap();
        context
            .push_message(&session, "assistant", &format!("reply {}", "text ".repeat(250)), None, None)
            .await
            .unwrap();
        context.compact(&session).await.unwrap();
        context.folds().unwrap()[0].id.clone()
    };

    // Reopen the store and hydrate a fresh service.
    let rdf = Arc::new(RdfStore::open(&graph).unwrap());
    let context = ContextService::open(rdf.clone(), rdf, &cfg, "test-model", None).unwrap();
    context.hydrate(&session).unwrap();
    let first = context.messages(&session).unwrap();
    assert_eq!(first.len(), 4, "transcript messages hydrate without duplicates");
    context.hydrate(&session).unwrap();
    let second = context.messages(&session).unwrap();
    assert_eq!(first, second);
    let recalled = context
        .recall_fold(&fold_id)
        .await
        .expect("persisted fold still recalls after restart");
    assert!(!recalled.is_empty());
    let error = context.recall_fold("missing-fold").await.unwrap_err();
    assert!(matches!(error, TalkError::NotFound(_)), "{error:?}");
}
