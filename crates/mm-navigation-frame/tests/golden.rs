//! Contract goldens (P9 exit artifact): WorkerCards, the Need Graph after the
//! 40-territory integration run, and a synthesis report with a refusal case.
//!
//! Golden files live in `tests/goldens/` and are compared as JSON values.
//! Regenerate deliberately with `UPDATE_GOLDENS=1 cargo test --test golden`,
//! never automatically.

mod common;

use mm_navigation_frame::{
    partition, InitialNeed, ItemKind, NavConfig, SearchRequest, Space, WorkerCard,
};
use serde_json::{json, Value};

fn load(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).expect("golden json")
}

fn check(name: &str, actual: &Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(name);
    if std::env::var("UPDATE_GOLDENS").is_ok() {
        std::fs::write(&path, serde_json::to_string_pretty(actual).expect("json"))
            .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
        return;
    }
    assert_eq!(actual, &load(name), "golden {name} drifted");
}

fn card_snapshot(space: &Space) -> Value {
    let map = partition(space, 12_000, 4);
    let cards = WorkerCard::cards(&map);
    json!({
        "territories": map.territories.len(),
        "total_chars": map.total_chars,
        "cards": cards.iter().map(|card| json!({
            "territory": card.territory_id,
            "description": card.description,
            "content_types": card.content_types,
            "topics": card.topics,
            "entities": card.searchable_entities,
            "size": card.size,
            "freshness": card.freshness,
        })).collect::<Vec<_>>(),
    })
}

#[test]
fn golden_worker_cards() {
    check("worker_cards.json", &card_snapshot(&common::spec_space()));
}

#[tokio::test]
async fn golden_need_graph() {
    let report = common::run_space(
        &common::spec_space(),
        SearchRequest::new("task-golden-1", "ledger hold compaction")
            .with_needs(common::integration_needs()),
        NavConfig::default(),
    )
    .await;
    let snapshot = json!({
        "graph": serde_json::to_value(&report.graph).expect("graph"),
        "demand": serde_json::to_value(&report.demand).expect("demand"),
        "stop_reason": report.stop_reason,
    });
    check("need_graph.json", &snapshot);
}

#[tokio::test]
async fn golden_synthesis_with_refusal() {
    let supported = common::run_space(
        &common::spec_space(),
        SearchRequest::new("task-golden-2", "ledger hold compaction")
            .with_needs(common::integration_needs()),
        NavConfig::default(),
    )
    .await;

    let empty_space = Space::new(
        "empty-answers",
        "v1",
        vec![common::item(
            "notes",
            "notes/general.md#body",
            "General Notes",
            ItemKind::Section,
            "General notes are about attendance and office hours.",
        )],
    )
    .expect("space");
    let refused = common::run_space(
        &empty_space,
        SearchRequest::new("task-golden-3", "What is vault retention")
            .with_needs(vec![InitialNeed::new("What is vault retention")]),
        NavConfig::default(),
    )
    .await;

    let snapshot = json!({
        "supported": {
            "complete": supported.synthesis.complete,
            "confidence": supported.synthesis.confidence,
            "rows": supported.synthesis.rows,
            "refused": supported.synthesis.refused,
            "answer": supported.synthesis.answer,
        },
        "refusal": {
            "complete": refused.synthesis.complete,
            "confidence": refused.synthesis.confidence,
            "rows": refused.synthesis.rows,
            "refused": refused.synthesis.refused,
            "open_needs": refused.synthesis.open_needs,
            "answer": refused.synthesis.answer,
            "note": refused.synthesis.note,
        },
    });
    check("synthesis.json", &snapshot);
}
