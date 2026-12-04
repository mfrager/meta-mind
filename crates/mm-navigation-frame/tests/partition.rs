//! P9 9.1: the partitioner is deterministic, bounded, a total disjoint cover,
//! and the cards it produces carry interface only.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use mm_navigation_frame::{partition, ItemKind, Space, SpaceItem, TerritoryMap, WorkerCard};
use proptest::prelude::*;

fn assert_cover(space: &Space, map: &TerritoryMap) {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for territory in &map.territories {
        assert!(!territory.item_ids.is_empty(), "empty territory");
        for id in &territory.item_ids {
            *seen.entry(id.as_str()).or_default() += 1;
        }
    }
    for item in &space.items {
        assert_eq!(
            seen.get(item.id.as_str()),
            Some(&1),
            "item {} is not in exactly one territory",
            item.id
        );
    }
    assert_eq!(seen.len(), space.items.len());
}

#[test]
fn partition_is_deterministic_and_a_disjoint_cover() {
    let space = common::spec_space();
    let first = partition(&space, 12_000, 4);
    let second = partition(&space, 12_000, 4);
    assert_eq!(first, second);
    assert_cover(&space, &first);
    assert!(first.territories.len() >= 40, "fixture has 40 territories");
    assert_eq!(
        first.total_chars,
        space
            .items
            .iter()
            .map(|item| item.text.chars().count())
            .sum::<usize>()
    );
}

#[test]
fn ids_are_stable_when_unrelated_items_appear() {
    let space = common::spec_space();
    let before = partition(&space, 12_000, 4);
    let mut items = space.items.clone();
    items.push(common::item(
        "new-unrelated",
        "zzz/new.md#body",
        "New Note",
        ItemKind::Section,
        "A new note about something else.",
    ));
    let grown = Space::new(&space.space_id, &space.version, items).expect("space");
    let after = partition(&grown, 12_000, 4);
    let before_ids: BTreeSet<&str> = before
        .territories
        .iter()
        .map(|territory| territory.id.as_str())
        .collect();
    let after_ids: BTreeSet<&str> = after
        .territories
        .iter()
        .map(|territory| territory.id.as_str())
        .collect();
    assert!(before_ids.is_subset(&after_ids));
    for territory in &before.territories {
        let same = after.territory(&territory.id).expect("same id");
        assert_eq!(same.item_ids, territory.item_ids);
        assert_eq!(same.content_hash, territory.content_hash);
    }
}

#[test]
fn size_and_depth_are_bounded_except_for_one_indivisible_item() {
    let space = common::spec_space();
    let map = partition(&space, 50, 3);
    for territory in &map.territories {
        assert!(
            territory.depth <= 3,
            "depth {} exceeds cap",
            territory.depth
        );
        if !territory.oversized {
            assert!(
                territory.size <= 50,
                "territory {} is {} chars",
                territory.id,
                territory.size
            );
        }
    }
    assert!(map.territories.iter().any(|territory| territory.oversized));
}

#[test]
fn a_huge_single_item_is_isolated_rather_than_split() {
    let huge = "retention ".repeat(5_000);
    let space = Space::new(
        "huge",
        "v1",
        vec![
            common::item(
                "huge",
                "huge/report.md#body",
                "Huge Report",
                ItemKind::Page,
                &huge,
            ),
            common::item(
                "small",
                "huge/report.md#summary",
                "Huge Summary",
                ItemKind::Section,
                "A short summary.",
            ),
        ],
    )
    .expect("space");
    let map = partition(&space, 1_000, 2);
    let oversized: Vec<_> = map
        .territories
        .iter()
        .filter(|territory| territory.oversized)
        .collect();
    assert_eq!(oversized.len(), 1);
    assert_eq!(oversized[0].item_ids, vec!["huge".to_string()]);
    assert!(map.territories.iter().all(|territory| territory.depth <= 2));
    assert_cover(&space, &map);
}

#[test]
fn worker_cards_carry_interface_not_content() {
    let space = common::spec_space();
    let map = partition(&space, 12_000, 4);
    let cards = WorkerCard::cards(&map);
    assert_eq!(cards.len(), map.territories.len());
    for (card, territory) in cards.iter().zip(map.territories.iter()) {
        assert_eq!(card.territory_id, territory.id);
        assert_eq!(card.size, territory.size);
        assert_eq!(card.freshness, territory.freshness);
        assert_eq!(card.content_types, territory.content_types);
        assert!(card.description.contains(&territory.key));
        assert!(!card.topics.is_empty());
    }
    let retention = map
        .territories
        .iter()
        .find(|territory| {
            territory
                .item_ids
                .contains(&"billing-retention-default".to_string())
        })
        .expect("retention territory");
    let card = WorkerCard::from_territory(retention);
    assert!(!card.search_text().contains("90 days"));
    assert!(card.search_text().contains("retention"));
}

#[test]
fn table_content_is_visible_only_as_a_content_type() {
    let space = common::spec_space();
    let map = partition(&space, 12_000, 4);
    let territory = map
        .territories
        .iter()
        .find(|territory| {
            territory
                .item_ids
                .contains(&"billing-archive-segments".to_string())
        })
        .expect("archive territory");
    assert!(territory.content_types.contains(&"table".to_string()));
    let card = WorkerCard::from_territory(territory);
    assert!(card.content_types.contains(&"table".to_string()));
    assert!(!card.search_text().contains("seven years"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_generated_space_has_a_deterministic_disjoint_cover(
        sizes in prop::collection::vec(1usize..600, 1..12),
        depth in 1u32..5,
    ) {
        let items: Vec<SpaceItem> = sizes
            .iter()
            .enumerate()
            .map(|(index, size)| SpaceItem {
                id: format!("item-{index}"),
                path: format!("dir{}/file{}.md#s", index % 3, index),
                title: format!("Title {index}"),
                kind: if index % 5 == 0 { ItemKind::Table } else { ItemKind::Section },
                text: "word ".repeat(*size),
                updated: "2026-11-30".into(),
            })
            .collect();
        let space = Space::new("prop", "v1", items).expect("space");
        let first = partition(&space, 500, depth);
        let second = partition(&space, 500, depth);
        prop_assert_eq!(&first, &second);
        let mut seen = BTreeSet::new();
        for territory in &first.territories {
            prop_assert!(!territory.item_ids.is_empty());
            prop_assert!(territory.depth <= depth);
            for id in &territory.item_ids {
                prop_assert!(seen.insert(id.clone()));
            }
        }
        prop_assert_eq!(seen.len(), space.items.len());
    }
}
