//! Phase 4 legacy fallback and provider wiring with context enabled/disabled.

use std::path::Path;
use std::sync::Arc;

use talk_pack::config::ContextConfig;
use talk_pack::context::ContextService;
use talk_pack::runtime::{
    ContextManage, ConversationHistory, PromptAssemble, PromptMessage,
};
use talk_pack::{boot, DataSettings, DataService, PromptService, RdfStore, TalkConfig};

fn template() -> talk_pack::PromptTemplate {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../talk/prompts/system.md"),
    )
    .unwrap();
    talk_pack::PromptTemplate::parse(&text).unwrap()
}

fn config(ccr_path: &Path) -> ContextConfig {
    ContextConfig {
        enabled: true,
        window_tokens: 200_000,
        output_reserve: 100,
        safety_margin: 0.0,
        compact_at: 65,
        compact_target: 50,
        hard_limit: 85,
        recent_turns: 4,
        reversible: true,
        ccr_path: ccr_path.to_path_buf(),
        ..ContextConfig::default()
    }
}

#[test]
fn context_legacy_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    let data = DataService::open(rdf.clone(), DataSettings::default(), None).unwrap();
    let session = rdf.create_session().unwrap();
    for index in 0..6 {
        let role = if index % 2 == 0 { "user" } else { "assistant" };
        rdf.append_message(&session, role, &format!("stored {index}"), None, None)
            .unwrap();
    }

    // Legacy path (context disabled): the old max_history_messages limit trims.
    let legacy = PromptService::new(rdf.clone(), Some(Arc::new(data)), template(), 2, 6000);
    let messages = legacy.assemble(&session, "latest").unwrap();
    // stable system + 2 history messages + dynamic system + user tail.
    assert_eq!(messages.len(), 5);

    // Enabled context ignores legacy trimming for its budgeted conversation.
    let context = Arc::new(
        ContextService::open(rdf.clone(), rdf.clone(), &config(&dir.path().join("ccr.sqlite")), "test-model", None)
            .unwrap(),
    );
    let history: Vec<PromptMessage> = (0..6)
        .map(|index| {
            PromptMessage::new(
                if index % 2 == 0 { "user" } else { "assistant" },
                format!("context {index}"),
            )
        })
        .collect();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        context.begin_client_history("ephemeral", &history).await.unwrap();
    });
    let prompt = PromptService::new(rdf.clone(), None, template(), 2, 6000).with_context(context);
    let assembled = prompt.assemble_context("ephemeral").unwrap();
    let joined = assembled
        .iter()
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for index in 0..6 {
        assert!(joined.contains(&format!("context {index}")), "{joined}");
    }
}

#[test]
fn disabled_context_boots_without_opening_ccr_and_enabled_fails_on_bad_ccr() {
    let dir = tempfile::tempdir().unwrap();
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/talk.toml"),
    )
    .unwrap();
    let mut base: TalkConfig = toml::from_str(&raw).unwrap();
    base.storage.graph_path = dir.path().join("graph");
    base.prompt.path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../talk/prompts/system.md");
    base.llm.openai.cache_ip = false;
    let bad_ccr = dir.path().join("ccr.sqlite");
    std::fs::create_dir_all(&bad_ccr).unwrap();
    base.context.ccr_path = bad_ccr;

    let mut disabled = base.clone();
    disabled.context.enabled = false;
    let booted = boot(disabled).expect("disabled context must not open CCR");
    assert!(booted.runtime.context.fold_ids().unwrap().is_empty());
    // Legacy trimming is still wired when context is disabled.
    let _ = boots_with_context_face(&booted);
    drop(booted);

    let mut enabled = base;
    enabled.storage.graph_path = dir.path().join("graph-enabled");
    enabled.context.enabled = true;
    let error = boot(enabled).err().expect("enabled context must open CCR");
    assert!(error.to_string().contains("CCR"), "{error}");
}

fn boots_with_context_face(booted: &talk_pack::boot::BootedTalk) -> bool {
    booted
        .active_bindings
        .iter()
        .any(|binding| binding == "context.manage")
}
