//! Organizer + Knowledge Pool (§4 P12 12a.4).
//!
//! Pool entries are compact structural records (signature → structure +
//! outcome), never transcripts. Signatures are normalized (lowercased,
//! punctuation stripped, tokens sorted) so near-duplicate queries share
//! structure; overfit entries (recommending an inapplicable structure) are
//! caught by the held-out check in tests.

use serde::{Deserialize, Serialize};

/// Which pattern to run and with what shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Composition {
    /// `review`, `voting`, or `planning`.
    pub pattern: String,
    /// Solver count.
    pub solvers: u32,
    /// Roles involved.
    pub roles: Vec<String>,
}

/// One pool entry: normalized signature → structure + outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PoolEntry {
    /// Normalized task signature.
    pub signature: String,
    /// Structure that was used.
    pub composition: Composition,
    /// Outcome (`pass` / `fail`).
    pub outcome: String,
}

/// Normalize a task signature: lowercase, alphanumeric tokens, sorted,
/// deduplicated.
#[must_use]
pub fn normalize_signature(task_text: &str) -> String {
    let mut tokens: Vec<String> = task_text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    tokens.sort();
    tokens.dedup();
    tokens.join(" ")
}

/// The knowledge pool: structural records with retrieval.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KnowledgePool {
    entries: Vec<PoolEntry>,
}

impl KnowledgePool {
    /// Empty pool.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record an outcome.
    pub fn record(&mut self, task_text: &str, composition: Composition, outcome: &str) {
        self.entries.push(PoolEntry {
            signature: normalize_signature(task_text),
            composition,
            outcome: outcome.into(),
        });
    }

    /// Retrieve the top-`k` entries by token overlap with the query.
    #[must_use]
    pub fn retrieve(&self, task_text: &str, top_k: usize) -> Vec<&PoolEntry> {
        let lowered = task_text.to_lowercase();
        let query: std::collections::BTreeSet<&str> = lowered
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let mut scored: Vec<(usize, &PoolEntry)> = self
            .entries
            .iter()
            .map(|entry| {
                let overlap = entry
                    .signature
                    .split_whitespace()
                    .filter(|token| query.contains(token))
                    .count();
                (overlap, entry)
            })
            .collect();
        scored.sort_by_key(|scored| std::cmp::Reverse(scored.0));
        scored
            .into_iter()
            .take(top_k.max(1))
            .filter(|(overlap, _)| *overlap > 0)
            .map(|(_, entry)| entry)
            .collect()
    }

    /// Entry count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Empty?
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Organize: pick a composition for the query. With a pool hit, reuse the
/// best retrieved passing structure; without one, fall back to the default
/// structure. Returns the composition and whether the pool was hit.
#[must_use]
pub fn organize(
    task_text: &str,
    pool: &KnowledgePool,
    top_k: usize,
    default: Composition,
) -> (Composition, bool) {
    let hits = pool.retrieve(task_text, top_k);
    if let Some(entry) = hits.into_iter().find(|entry| entry.outcome == "pass") {
        (entry.composition.clone(), true)
    } else {
        (default, false)
    }
}
