//! Phase 4 VFS fold recall views over `/conversation/history/folds`.

use std::sync::Arc;

use talk_pack::config::ContextConfig;
use talk_pack::context::ContextService;
use talk_pack::runtime::{ContextManage, ConversationHistory, EnvironmentFiles};
use talk_pack::{DataService, DataSettings, RdfStore, VfsFiles};
use vfs_projection::VfsError;

fn config(ccr_path: &std::path::Path) -> ContextConfig {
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
async fn context_vfs_recall_view() {
    let dir = tempfile::tempdir().unwrap();
    let rdf = Arc::new(RdfStore::in_memory().unwrap());
    rdf.ensure_session("session").unwrap();
    let data = Arc::new(DataService::open(rdf.clone(), DataSettings::default(), None).unwrap());
    let context = Arc::new(
        ContextService::open(
            rdf.clone(),
            rdf.clone(),
            &config(&dir.path().join("ccr.sqlite")),
            "test-model",
            None,
        )
        .unwrap(),
    );
    for index in 0..12 {
        let role = if index % 2 == 0 { "user" } else { "assistant" };
        let content = format!("recall message {index:02} {}", "detail ".repeat(20));
        context
            .push_message("session", role, &content, None, None)
            .await
            .unwrap();
    }
    context.compact("session").await.unwrap();
    let folds = context.folds().unwrap();
    assert!(!folds.is_empty());
    let fold_id = folds[0].id.clone();

    let files = VfsFiles::with_data(rdf.clone(), rdf.clone(), data.clone())
        .unwrap()
        .with_context(context.clone());

    let listed = files.list("/conversation/history/folds").unwrap();
    assert!(listed.contains(&fold_id), "{listed:?}");
    let path = format!("/conversation/history/folds/{fold_id}");
    let content = String::from_utf8(files.read(&path).unwrap()).unwrap();
    assert!(content.contains("recall message") || content.contains("detail"), "{content}");
    // No raw RDF or internal metadata is exposed in the recall view.
    assert!(!content.contains("urn:talk"), "{content}");
    assert!(!content.contains("graph:context"), "{content}");

    let info = files
        .lsinfo("/conversation/history/folds", &talk_pack::LsInfoOptions::default())
        .unwrap();
    assert!(info.contains(&fold_id), "{info}");
    assert!(!info.contains("urn:talk"), "{info}");
    assert!(!info.contains("ogham"), "{info}");

    // Writes and misses are denied or not found.
    assert!(matches!(
        files.write(&path, b"x"),
        Err(VfsError::Denied(_))
    ));
    assert!(matches!(
        files.read("/conversation/history/folds/missing-fold"),
        Err(VfsError::NotFound(_))
    ));
    // RDF views never expose the context fold graph.
    let rdf_view = files
        .rdf_query("SELECT ?path ?value WHERE { ?node <urn:talk:value> ?value }")
        .unwrap();
    assert!(!rdf_view.contains("urn:talk:graph:context"), "{rdf_view}");
    assert!(!rdf_view.contains(&fold_id), "{rdf_view}");
}
