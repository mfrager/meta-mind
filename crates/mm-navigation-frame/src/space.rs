//! Deterministic partition of an information space into territories (P9 9.1).
//!
//! The space is whatever the deployment can enumerate: file paths, sections,
//! tables, sites. The partitioner is a pure function of
//! `(items, max_territory_size, max_territory_depth)`, so the same space
//! always yields the same map, and every territory id stays valid for the
//! query's lifetime. That stability is what lets evidence, recovery, and the
//! RDF record reference a territory long after routing moved on.
//!
//! Grouping rule: items sort by `(group_key, path, id)` where `group_key` is
//! the path prefix at no more than `max_territory_depth` segments. A group is
//! split into contiguous parts when it exceeds `max_territory_size`. A single
//! item larger than the bound becomes its own territory and is flagged
//! `oversized` rather than being split mid-passage: the worker's action
//! budget bounds reading, and the depth cap bounds subdivision.
//!
//! `scripts/nav_index.py` mirrors this file byte for byte; parity is tested.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::text::{content_words, hash_text, sanitize, tokens};

/// What a space item is, as far as routing is allowed to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// A prose section.
    Section,
    /// A table.
    Table,
    /// A whole page.
    Page,
    /// A site or external collection.
    Site,
}

impl ItemKind {
    /// Stable label used in descriptions and RDF.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Section => "section",
            Self::Table => "table",
            Self::Page => "page",
            Self::Site => "site",
        }
    }
}

/// One addressable piece of the information space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceItem {
    /// Stable item id (unique inside a space).
    pub id: String,
    /// Slash-separated path, optionally with a `#fragment`.
    pub path: String,
    /// Human title (heading or page title).
    pub title: String,
    /// Item kind.
    pub kind: ItemKind,
    /// Item text.
    pub text: String,
    /// ISO date or timestamp of the last change.
    pub updated: String,
}

/// An enumerable information space and its version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    /// Space id (`product-docs`).
    pub space_id: String,
    /// Version, advanced by the index job, never by a query.
    pub version: String,
    /// Items, in space order (the partitioner sorts them itself).
    pub items: Vec<SpaceItem>,
}

impl Space {
    /// Validate uniqueness and non-emptiness.
    pub fn new(
        space_id: impl Into<String>,
        version: impl Into<String>,
        items: Vec<SpaceItem>,
    ) -> Result<Self, SpaceError> {
        let space = Self {
            space_id: space_id.into(),
            version: version.into(),
            items,
        };
        if space.items.is_empty() {
            return Err(SpaceError::Empty);
        }
        let mut seen = std::collections::BTreeSet::new();
        for item in &space.items {
            if item.id.trim().is_empty() {
                return Err(SpaceError::EmptyId);
            }
            if item.path.trim().is_empty() {
                return Err(SpaceError::EmptyPath(item.id.clone()));
            }
            if !seen.insert(item.id.clone()) {
                return Err(SpaceError::Duplicate(item.id.clone()));
            }
        }
        Ok(space)
    }

    /// Look up one item.
    #[must_use]
    pub fn item(&self, id: &str) -> Option<&SpaceItem> {
        self.items.iter().find(|item| item.id == id)
    }
}

/// Space construction failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpaceError {
    /// No items.
    #[error("information space is empty")]
    Empty,
    /// An item id is blank.
    #[error("an information-space item has an empty id")]
    EmptyId,
    /// An item path is blank.
    #[error("item `{0}` has an empty path")]
    EmptyPath(String),
    /// Two items share an id.
    #[error("duplicate space item `{0}`")]
    Duplicate(String),
}

/// One bounded region of the space: the resource a worker owns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Territory {
    /// Stable id (`territory:product-docs:docs-billing`).
    pub id: String,
    /// Order in the map.
    pub ordinal: u32,
    /// Path prefix that names the territory.
    pub key: String,
    /// Item ids, in reading order.
    pub item_ids: Vec<String>,
    /// Sum of item characters.
    pub size: usize,
    /// Path depth of the key.
    pub depth: u32,
    /// Newest `updated` value in the territory.
    pub freshness: String,
    /// Distinct item kinds, sorted.
    pub content_types: Vec<String>,
    /// Salient content words from the item titles.
    pub topics: Vec<String>,
    /// Searchable names (capitalised or identifier-like title tokens).
    pub entities: Vec<String>,
    /// Deterministic one-sentence card description.
    pub description: String,
    /// Hash over `(item id, size)` pairs.
    pub content_hash: String,
    /// A single item exceeded the size bound and could not be split.
    pub oversized: bool,
}

/// The fixed map produced for one query's lifetime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerritoryMap {
    /// Space id.
    pub space_id: String,
    /// Space version.
    pub version: String,
    /// Territories in ordinal order.
    pub territories: Vec<Territory>,
    /// Total characters covered.
    pub total_chars: usize,
}

impl TerritoryMap {
    /// Territories in map order.
    #[must_use]
    pub fn territories(&self) -> &[Territory] {
        &self.territories
    }

    /// Look up a territory by id.
    #[must_use]
    pub fn territory(&self, id: &str) -> Option<&Territory> {
        self.territories.iter().find(|territory| territory.id == id)
    }

    /// Items of one territory, in map order.
    #[must_use]
    pub fn items_of<'a>(&'a self, space: &'a Space, id: &str) -> Vec<&'a SpaceItem> {
        self.territory(id)
            .map(|territory| {
                territory
                    .item_ids
                    .iter()
                    .filter_map(|item| space.item(item))
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn path_segments(path: &str) -> Vec<&str> {
    path.split('#')
        .next()
        .unwrap_or(path)
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// Group key: at most `depth` path segments, joined by `/`.
#[must_use]
pub fn group_key(path: &str, depth: u32) -> String {
    let segments = path_segments(path);
    let limit = usize::try_from(depth).unwrap_or(usize::MAX).max(1);
    segments
        .iter()
        .take(limit)
        .copied()
        .collect::<Vec<_>>()
        .join("/")
}

fn key_depth(key: &str) -> u32 {
    u32::try_from(key.split('/').filter(|segment| !segment.is_empty()).count()).unwrap_or(u32::MAX)
}

fn title_topics(titles: &[&str]) -> Vec<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for title in titles {
        for word in content_words(title) {
            *counts.entry(word).or_default() += 1;
        }
    }
    let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
    ranked.into_iter().take(6).map(|(word, _)| word).collect()
}

fn title_entities(titles: &[&str]) -> Vec<String> {
    let mut found = std::collections::BTreeSet::new();
    for title in titles {
        for token in tokens(title) {
            let starts_upper = title
                .split(|char: char| !char.is_alphanumeric())
                .any(|word| word.to_lowercase() == token && word.starts_with(char::is_uppercase));
            if starts_upper || token.chars().any(|char| char.is_ascii_digit()) {
                found.insert(token);
            }
        }
    }
    found.into_iter().take(8).collect()
}

fn describe(key: &str, count: usize, kinds: &[String], topics: &[String]) -> String {
    let kinds = if kinds.is_empty() {
        "items".to_string()
    } else {
        kinds.join("/")
    };
    if topics.is_empty() {
        format!("{key}: {count} {kinds}")
    } else {
        let topics = topics
            .iter()
            .take(4)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        format!("{key}: {count} {kinds} about {topics}")
    }
}

/// Partition a space into a fixed, total, disjoint territory map.
#[must_use]
pub fn partition(space: &Space, max_size: usize, max_depth: u32) -> TerritoryMap {
    let max_size = max_size.max(1);
    let mut ordered: Vec<&SpaceItem> = space.items.iter().collect();
    ordered.sort_by(|left, right| {
        group_key(&left.path, max_depth)
            .cmp(&group_key(&right.path, max_depth))
            .then(left.path.cmp(&right.path))
            .then(left.id.cmp(&right.id))
    });

    let mut groups: Vec<(String, Vec<&SpaceItem>)> = Vec::new();
    for item in ordered {
        let key = group_key(&item.path, max_depth);
        match groups.last_mut() {
            Some((last_key, items)) if *last_key == key => items.push(item),
            _ => groups.push((key, vec![item])),
        }
    }

    let mut territories = Vec::new();
    for (key, items) in groups {
        let mut part = 1usize;
        let mut chunk: Vec<&SpaceItem> = Vec::new();
        let mut chunk_size = 0usize;
        let mut flush = |chunk: &mut Vec<&SpaceItem>, chunk_size: &mut usize, part: &mut usize| {
            if chunk.is_empty() {
                return;
            }
            let suffix = if *part == 1 {
                String::new()
            } else {
                format!("-part{part}")
            };
            let id = format!(
                "territory:{}:{}{suffix}",
                sanitize(&space.space_id),
                sanitize(&key)
            );
            let titles: Vec<&str> = chunk.iter().map(|item| item.title.as_str()).collect();
            let mut kinds: Vec<String> = chunk
                .iter()
                .map(|item| item.kind.as_str().to_string())
                .collect();
            kinds.sort();
            kinds.dedup();
            let topics = title_topics(&titles);
            let entities = title_entities(&titles);
            let freshness = chunk
                .iter()
                .map(|item| item.updated.clone())
                .max()
                .unwrap_or_default();
            let oversized = chunk.len() == 1 && *chunk_size > max_size;
            let content_hash = hash_text(
                &chunk
                    .iter()
                    .map(|item| format!("{}:{}", item.id, item.text.len()))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            let territory = Territory {
                id,
                ordinal: u32::try_from(territories.len()).unwrap_or(u32::MAX),
                key: key.clone(),
                item_ids: chunk.iter().map(|item| item.id.clone()).collect(),
                size: *chunk_size,
                depth: key_depth(&key),
                freshness,
                content_types: kinds.clone(),
                description: describe(&key, chunk.len(), &kinds, &topics),
                topics,
                entities,
                content_hash,
                oversized,
            };
            territories.push(territory);
            chunk.clear();
            *chunk_size = 0;
            *part += 1;
        };
        for item in items {
            let item_size = item.text.chars().count();
            if !chunk.is_empty() && chunk_size + item_size > max_size {
                flush(&mut chunk, &mut chunk_size, &mut part);
            }
            chunk.push(item);
            chunk_size += item_size;
        }
        flush(&mut chunk, &mut chunk_size, &mut part);
    }

    TerritoryMap {
        space_id: space.space_id.clone(),
        version: space.version.clone(),
        total_chars: space
            .items
            .iter()
            .map(|item| item.text.chars().count())
            .sum(),
        territories,
    }
}
