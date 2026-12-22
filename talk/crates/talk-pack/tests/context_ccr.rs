//! Phase 4 persistent CCR recall, missing-entry errors, and boot failure.

use std::path::Path;
use std::sync::Arc;

use talk_pack::config::ContextConfig;
use talk_pack::context::ContextService;
use talk_pack::runtime::{ContextManage, ConversationHistory};
use talk_pack::{boot, RdfStore, TalkConfig, TalkError};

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

fn service(dir: &Path) -> (Arc<RdfStore>, ContextService) {
    let cfg = small_config(&dir.join("ccr.sqlite"));
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    rdf.ensure_session("session").unwrap();
    let service = ContextService::open(rdf.clone(), rdf.clone(), &cfg, "test-model", None).unwrap();
    (rdf, service)
}

async fn make_fold(service: &ContextService) {
    for index in 0..12 {
        let role = if index % 2 == 0 { "user" } else { "assistant" };
        let content = format!("folded message {index:02} {}", "original text ".repeat(14));
        service
            .push_message("session", role, &content, None, None)
            .await
            .unwrap();
    }
    service.compact("session").await.unwrap();
}

fn boot_config(dir: &Path, ccr_path: &Path) -> TalkConfig {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .unwrap();
    let mut config: TalkConfig = toml::from_str(&raw).unwrap();
    config.storage.graph_path = dir.join("graph");
    config.context.ccr_path = ccr_path.to_path_buf();
    config.prompt.path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../talk/prompts/system.md");
    config.llm.openai.cache_ip = false;
    config.context.enabled = true;
    config.context.reversible = true;
    config
}

#[tokio::test]
async fn context_recall_fold() {
    let dir = tempfile::tempdir().unwrap();
    let (_rdf, service) = service(dir.path());
    make_fold(&service).await;
    assert!(
        dir.path().join("ccr.sqlite").exists(),
        "SQLite CCR file must be created"
    );
    let folds = service.folds().unwrap();
    assert!(!folds.is_empty());
    let first = &folds[0].id;
    let original = service.recall_fold(first).await.unwrap();
    assert!(!original.is_empty());
    assert!(
        original.contains("folded message") || original.contains("original text"),
        "{original}"
    );
}

#[tokio::test]
async fn missing_ccr_entry_is_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let (_rdf, service) = service(dir.path());
    make_fold(&service).await;
    let fold_id = service.folds().unwrap()[0].id.clone();

    // Delete the original from CCR, keeping only the fold ledger entry.
    service
        .ccr()
        .expect("CCR store open")
        .delete(&fold_id)
        .await
        .unwrap();
    let error = service
        .recall_fold(&fold_id)
        .await
        .expect_err("missing CCR entry must not be an empty success");
    assert!(matches!(error, TalkError::NotFound(_)), "{error:?}");
    assert!(error.to_string().contains("missing"), "{error}");
    assert!(error.to_string().contains(&fold_id), "{error}");

    let unknown = service.recall_fold("fold-does-not-exist").await.unwrap_err();
    assert!(matches!(unknown, TalkError::NotFound(_)), "{unknown:?}");
}

#[test]
fn ccr_open_failure_fails_boot() {
    let dir = tempfile::tempdir().unwrap();
    // A directory cannot be opened as a SQLite database file.
    let ccr_dir = dir.path().join("ccr.sqlite");
    std::fs::create_dir_all(&ccr_dir).unwrap();
    let error = boot(boot_config(dir.path(), &ccr_dir))
        .err()
        .expect("boot must fail when the CCR store cannot open");
    let message = error.to_string();
    assert!(message.contains("CCR"), "{message}");
    assert!(message.contains("ccr.sqlite"), "{message}");
}
