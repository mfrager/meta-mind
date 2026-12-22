//! Phase 4 context budget math and fail-closed hard limit.

use std::sync::Arc;

use talk_pack::config::ContextConfig;
use talk_pack::context::budget::compute_budget;
use talk_pack::context::ContextService;
use talk_pack::runtime::{ContextManage, ConversationHistory};
use talk_pack::{DataSettings, DataService, RdfStore};

fn config(ccr_path: &std::path::Path) -> ContextConfig {
    ContextConfig {
        enabled: true,
        window_tokens: 1000,
        output_reserve: 100,
        safety_margin: 0.0,
        compact_at: 65,
        compact_target: 50,
        hard_limit: 85,
        recent_turns: 2,
        reversible: true,
        ccr_path: ccr_path.to_path_buf(),
        ..ContextConfig::default()
    }
}

fn service(_dir: &std::path::Path, config: &ContextConfig) -> ContextService {
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = DataService::open(rdf.clone(), DataSettings::default(), None).unwrap();
    let _ = data;
    rdf.ensure_session("session").unwrap();
    ContextService::open(rdf.clone(), rdf, config, "test-model", None).unwrap()
}

#[test]
fn context_budget_math() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir.path().join("ccr.sqlite"));
    let info = compute_budget(&cfg, None).unwrap();
    assert_eq!(info.window_tokens, 1000);
    // 1000 - 100 reserve = 900 usable.
    assert_eq!(info.usable_tokens, 900);
    assert_eq!(info.compact_at_tokens, 585);
    assert_eq!(info.compact_target_tokens, 450);
    assert_eq!(info.hard_limit_tokens, 765);

    // The smaller of configured window and model window is used.
    let model_limited = compute_budget(&cfg, Some(800)).unwrap();
    assert_eq!(model_limited.window_tokens, 800);
    assert_eq!(model_limited.usable_tokens, 700);

    // Safety margin is removed before thresholds are taken.
    let mut with_margin = cfg.clone();
    with_margin.safety_margin = 0.1;
    let margin = compute_budget(&with_margin, Some(800)).unwrap();
    assert_eq!(margin.usable_tokens, 630);

    // Thresholds fail clearly.
    assert!(cfg.clone().window_tokens == 0
        || compute_budget(
            &ContextConfig {
                window_tokens: 0,
                ..cfg.clone()
            },
            None
        )
        .is_err());
    let no_room = ContextConfig {
        window_tokens: 100,
        output_reserve: 100,
        ..cfg
    };
    assert!(compute_budget(&no_room, None).is_err());
}

#[tokio::test]
async fn context_hard_limit_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ContextConfig {
        enabled: true,
        window_tokens: 300,
        output_reserve: 100,
        safety_margin: 0.0,
        compact_at: 50,
        compact_target: 30,
        hard_limit: 80,
        recent_turns: 1,
        reversible: true,
        ccr_path: dir.path().join("ccr.sqlite"),
        ..ContextConfig::default()
    };
    let service = service(dir.path(), &cfg);
    // ~200 tokens for one protected user message, above the 160-token hard limit.
    let huge = "important user request ".repeat(40);
    service
        .push_message("session", "user", &huge, None, None)
        .await
        .unwrap();
    let before = service.messages("session").unwrap();
    assert_eq!(before.len(), 1);
    let error = service
        .compact("session")
        .await
        .expect_err("oversized prompt must fail closed");
    assert!(
        matches!(error, talk_pack::TalkError::ContextTooLarge(_)),
        "{error:?}"
    );
    let after = service.messages("session").unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].content, huge);
}
