//! Shared fixtures: a small product-docs space with three answer territories,
//! one relevant-looking distractor, and generated bulk notes that bring the
//! map to 40 territories.
//!
//! The hand-written sections keep expected answers checkable; the generated
//! ones give the partitioner and router a realistic pool without answering
//! any need.

#![allow(dead_code)]

use async_trait::async_trait;
use mm_navigation_frame::{
    partition, HeuristicDecider, InitialNeed, LexicalResolutionJudge, LocalFallback, NavConfig,
    NeedDrivenSearchCoordinator, SearchRequest, Space, SpaceItem, WorkerError, WorkerReport,
    WorkerSet,
};

pub const VERSION: &str = "2026-11-30";

pub fn item(
    id: &str,
    path: &str,
    title: &str,
    kind: mm_navigation_frame::ItemKind,
    text: &str,
) -> SpaceItem {
    SpaceItem {
        id: id.into(),
        path: path.into(),
        title: title.into(),
        kind,
        text: text.into(),
        updated: VERSION.into(),
    }
}

use mm_navigation_frame::ItemKind::{Section, Table};

/// The hand-written part of the space (9 territories).
fn hand_written() -> Vec<SpaceItem> {
    vec![
        item(
            "billing-retention-default",
            "docs/billing/retention.md#default",
            "Ledger Retention",
            Section,
            "Ledger retention is 90 days by default.",
        ),
        item(
            "billing-retention-exceptions",
            "docs/billing/retention.md#exceptions",
            "Retention Exceptions",
            Section,
            "Retention exceptions require an approved ticket from the Steward.",
        ),
        item(
            "billing-archive-compaction",
            "docs/billing/archive.md#compaction",
            "Archive Compaction",
            Section,
            "Archive compaction often runs weekly by an operator job.",
        ),
        item(
            "billing-archive-citation",
            "docs/billing/archive.md#citation",
            "Citation Chain",
            Section,
            "Compaction preserves the citation chain.",
        ),
        item(
            "billing-archive-segments",
            "docs/billing/archive.md#segments",
            "Cold Segments",
            Table,
            "Cold segments are stored for seven years.",
        ),
        item(
            "legal-hold-rules",
            "docs/legal/hold.md#rules",
            "Legal Hold",
            Section,
            "Legal hold blocks deletion until counsel clears the case.",
        ),
        item(
            "legal-hold-review",
            "docs/legal/hold.md#review",
            "Hold Review",
            Section,
            "Hold reviews happen monthly by the compliance desk.",
        ),
        item(
            "ops-rotation-keys",
            "docs/ops/rotation.md#keys",
            "Key Rotation",
            Section,
            "Keys rotate every 30 days through the Keyring service.",
        ),
        item(
            "marketing-retention",
            "docs/marketing/retention.md#campaign",
            "Customer Retention",
            Section,
            "Customer retention campaigns target churn with discounts.",
        ),
    ]
}

/// A 40-territory space (hand-written answers plus generated bulk notes).
#[must_use]
pub fn spec_space() -> Space {
    let mut items = hand_written();
    for index in 0..35 {
        items.push(item(
            &format!("bulk-{index:02}"),
            &format!("docs/bulk/note-{index:02}.md#body"),
            &format!("Meeting Minutes {index:02}"),
            Section,
            &format!("Meeting minutes {index:02} record attendance for team {index:02}."),
        ));
    }
    Space::new("product-docs", VERSION, items).expect("space")
}

/// The four needs of the integration query, one per answer fact.
#[must_use]
pub fn integration_needs() -> Vec<InitialNeed> {
    vec![
        InitialNeed::new("How long is ledger retention"),
        InitialNeed::new("Who approves retention exceptions"),
        InitialNeed::new("What does legal hold block"),
        InitialNeed::new("How often does archive compaction run"),
    ]
}

/// Fixed 8-unit evidence fixture embedded in `factor`× the distractors.
#[must_use]
pub fn intervention_space(factor: usize) -> Space {
    let mut items = Vec::new();
    for shard in 0..4 {
        for fact in 0..2 {
            items.push(item(
                &format!("fact-{shard}-{fact}"),
                &format!("evidence/shard-{shard}.md#fact-{fact}"),
                &format!("Shard{shard} Ledger"),
                Section,
                &format!("Shard{shard} retention value {fact} is recorded for ledger {shard}."),
            ));
        }
    }
    let distractor_tags = ["alpha", "bravo", "charlie", "delta"];
    for index in 0..(4 * factor) {
        let tag = distractor_tags[index % distractor_tags.len()];
        items.push(item(
            &format!("noise-{index:03}"),
            &format!("noise/{tag}-{index:03}.md#notes"),
            &format!("{tag} minutes {index:03}"),
            Section,
            &format!("{tag} minutes {index:03} list unrelated attendance for team {index:03}."),
        ));
    }
    Space::new("intervention", VERSION, items).expect("space")
}

/// Needs for the space intervention: one per evidence territory.
#[must_use]
pub fn intervention_needs() -> Vec<InitialNeed> {
    (0..4)
        .map(|shard| InitialNeed::new(format!("What is shard{shard} retention value")))
        .collect()
}

/// A fixed corpus holding `units` evidence units, two per territory.
#[must_use]
pub fn demand_space(units: usize) -> (Space, Vec<InitialNeed>) {
    let territories = units.div_ceil(2).max(1);
    let mut items = Vec::new();
    let mut needs = Vec::new();
    for territory in 0..territories {
        for fact in 0..2 {
            items.push(item(
                &format!("demand-{territory}-{fact}"),
                &format!("demand/t-{territory}.md#fact-{fact}"),
                &format!("Sigma{territory} Retention"),
                Section,
                &format!(
                    "Sigma{territory} retention value {fact} is recorded for shard {territory}."
                ),
            ));
        }
        needs.push(InitialNeed::new(format!(
            "What is sigma{territory} retention"
        )));
    }
    (Space::new("demand", VERSION, items).expect("space"), needs)
}

/// Space whose only answer lives behind a paywall; fallback can still find it.
#[must_use]
pub fn fallback_space() -> Space {
    Space::new(
        "paywalled",
        VERSION,
        vec![
            item(
                "public-intro",
                "public/intro.md#body",
                "Introduction",
                Section,
                "The introduction describes the public overview.",
            ),
            item(
                "vault-retention",
                "vault/retention.md#body",
                "Vault Retention",
                Section,
                "Vault retention is 365 days for sealed records.",
            ),
        ],
    )
    .expect("space")
}

/// A worker that refuses every call (paywalled territory).
#[derive(Debug)]
pub struct PaywalledWorker {
    card: mm_navigation_frame::WorkerCard,
}

impl PaywalledWorker {
    #[must_use]
    pub fn new(card: mm_navigation_frame::WorkerCard) -> Self {
        Self { card }
    }
}

#[async_trait]
impl mm_navigation_frame::NavigationWorker for PaywalledWorker {
    fn card(&self) -> &mm_navigation_frame::WorkerCard {
        &self.card
    }

    async fn search(
        &self,
        request: &mm_navigation_frame::WorkerRequest,
    ) -> Result<WorkerReport, WorkerError> {
        let _ = request;
        Err(WorkerError::Unavailable(
            self.card.territory_id.clone(),
            "subscription required".into(),
        ))
    }
}

/// Run a local search over `space` with the default judge and decider.
pub async fn run_space(
    space: &Space,
    request: SearchRequest,
    config: NavConfig,
) -> mm_navigation_frame::RunReport {
    let map = partition(space, config.max_territory_size, config.max_territory_depth);
    let workers = WorkerSet::from_space(&map, space);
    let judge = LexicalResolutionJudge::new(config.resolve_threshold);
    let decider = HeuristicDecider::default();
    let fallback = LocalFallback::new(space);
    let coordinator = NeedDrivenSearchCoordinator::new(config, &judge, &decider, &workers)
        .with_fallback(&fallback);
    coordinator.search(request).await.expect("search")
}
