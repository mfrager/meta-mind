//! `WorkerCard`: the only thing routing reads (P9 9.2, O12).
//!
//! A card carries the territory's interface — what it is about, which kinds
//! of content it holds, how large it is, how fresh — and none of its content.
//! `NavigationFrame` passes cards to the router and never the items, so a
//! routing decision cannot smuggle a passage into the coordinator's context:
//! context invariance (PR) is a property of this type boundary, not of
//! discipline.

use serde::{Deserialize, Serialize};

use crate::space::{Territory, TerritoryMap};

/// Routing-visible description of one territory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerCard {
    /// Territory this card describes.
    pub territory_id: String,
    /// One-sentence description.
    pub description: String,
    /// Content kinds (`section`, `table`, `page`, `site`).
    pub content_types: Vec<String>,
    /// Salient terms.
    pub topics: Vec<String>,
    /// Searchable names.
    pub searchable_entities: Vec<String>,
    /// Characters in the territory.
    pub size: usize,
    /// Newest change timestamp.
    pub freshness: String,
}

impl WorkerCard {
    /// Build a card from a territory. This is the only constructor: a card
    /// can never be built from item content.
    #[must_use]
    pub fn from_territory(territory: &Territory) -> Self {
        Self {
            territory_id: territory.id.clone(),
            description: territory.description.clone(),
            content_types: territory.content_types.clone(),
            topics: territory.topics.clone(),
            searchable_entities: territory.entities.clone(),
            size: territory.size,
            freshness: territory.freshness.clone(),
        }
    }

    /// One card per territory, in map order.
    #[must_use]
    pub fn cards(map: &TerritoryMap) -> Vec<Self> {
        map.territories.iter().map(Self::from_territory).collect()
    }

    /// Everything routing may match against, as one string.
    #[must_use]
    pub fn search_text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.description,
            self.content_types.join(" "),
            self.topics.join(" "),
            self.searchable_entities.join(" ")
        )
    }
}
