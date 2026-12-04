//! Shared text utilities: clean lexical similarity, polarity, and hashing.
//!
//! The navigation plane is deliberately non-LLM on its ranking path (stage 1
//! of routing), so the tokenizer has to be deterministic and shared by the
//! partitioner, the router, the worker, and the resolution judge. Suffix
//! stripping is the same light stemmer the knowledge plane uses, which keeps
//! "rotates"/"rotation"/"rotating" in one bucket without a stemming crate.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};

/// Lowercase alphanumeric tokens, in order, with no stemming.
#[must_use]
pub fn tokens(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    for char in text.chars() {
        if char.is_alphanumeric() {
            current.extend(char.to_lowercase());
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "being", "by", "can", "could", "do", "does",
    "for", "from", "had", "has", "have", "how", "if", "in", "into", "is", "it", "its", "may",
    "must", "no", "not", "of", "on", "only", "or", "that", "the", "their", "them", "then", "there",
    "these", "they", "this", "those", "to", "under", "was", "were", "what", "when", "where",
    "which", "who", "whom", "whose", "why", "will", "with", "without", "would",
];

/// Is `word` a stopword for content matching?
#[must_use]
pub fn is_stopword(word: &str) -> bool {
    STOPWORDS.contains(&word)
}

/// Lowercase alphanumeric tokens with a light suffix strip, minus stopwords.
#[must_use]
pub fn content_words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = tokens(text)
        .into_iter()
        .filter(|word| !is_stopword(word))
        .map(|word| stem(&word))
        .collect();
    out.dedup();
    out
}

/// Content-word set (deduplicated, sorted).
#[must_use]
pub fn content_set(text: &str) -> BTreeSet<String> {
    content_words(text).into_iter().collect()
}

/// Shared-content-word overlap of two texts.
#[must_use]
pub fn overlap(left: &str, right: &str) -> usize {
    let left = content_set(left);
    let right = content_set(right);
    left.intersection(&right).count()
}

/// Fraction of `need`'s content words that appear in `evidence`.
#[must_use]
pub fn coverage(need: &str, evidence: &str) -> f64 {
    let need_words = content_set(need);
    if need_words.is_empty() {
        return 0.0;
    }
    let evidence_words = content_set(evidence);
    need_words.intersection(&evidence_words).count() as f64 / need_words.len() as f64
}

/// Light suffix strip shared with the knowledge plane.
#[must_use]
pub fn stem(word: &str) -> String {
    for suffix in ["ing", "ed", "es", "s"] {
        if word.len() > suffix.len() + 3 {
            if let Some(stripped) = word.strip_suffix(suffix) {
                return stripped.to_string();
            }
        }
    }
    word.to_string()
}

/// Does `text` contain a denial cue?
#[must_use]
pub fn has_denial(text: &str) -> bool {
    let lower = format!(" {} ", text.to_lowercase());
    [
        " not ",
        " never ",
        " no ",
        " none ",
        " cannot ",
        " isn't ",
        " aren't ",
        " don't ",
        " doesn't ",
    ]
    .iter()
    .any(|cue| lower.contains(cue))
}

/// `-1` when the passage denies, `+1` when it affirms, `0` when neutral.
#[must_use]
pub fn polarity(text: &str) -> i8 {
    if has_denial(text) {
        -1
    } else {
        1
    }
}

/// Character trigram multiset used as the deterministic "dense" signal.
///
/// A real deployment can swap a vector index behind
/// [`crate::router::DenseScorer`]; the default keeps routing auditable and
/// dependency-free, and the fusion step is identical either way.
#[must_use]
pub fn trigrams(text: &str) -> Vec<String> {
    let normalized: Vec<char> = text
        .to_lowercase()
        .chars()
        .map(|char| if char.is_alphanumeric() { char } else { ' ' })
        .collect();
    let mut out = Vec::new();
    if normalized.len() < 3 {
        return out;
    }
    for window in normalized.windows(3) {
        let gram: String = window.iter().collect();
        if gram.trim().is_empty() {
            continue;
        }
        out.push(gram);
    }
    out
}

/// Cosine similarity of two trigram multisets.
#[must_use]
pub fn trigram_cosine(left: &str, right: &str) -> f64 {
    let mut left_counts = std::collections::BTreeMap::new();
    for gram in trigrams(left) {
        *left_counts.entry(gram).or_insert(0usize) += 1;
    }
    let mut right_counts = std::collections::BTreeMap::new();
    for gram in trigrams(right) {
        *right_counts.entry(gram).or_insert(0usize) += 1;
    }
    let dot: f64 = left_counts
        .iter()
        .map(|(gram, count)| {
            right_counts
                .get(gram)
                .map_or(0.0, |other| (*count * *other) as f64)
        })
        .sum();
    let left_norm: f64 = left_counts
        .values()
        .map(|count| (*count * *count) as f64)
        .sum();
    let right_norm: f64 = right_counts
        .values()
        .map(|count| (*count * *count) as f64)
        .sum();
    if left_norm == 0.0 || right_norm == 0.0 {
        return 0.0;
    }
    dot / (left_norm.sqrt() * right_norm.sqrt())
}

/// `sha256:<hex>` of a byte slice.
#[must_use]
pub fn hash_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

/// `sha256:<hex>` of a string.
#[must_use]
pub fn hash_text(text: &str) -> String {
    hash_bytes(text.as_bytes())
}

/// Collapse whitespace and lowercase.
#[must_use]
pub fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Sanitize an id for an IRI path segment.
#[must_use]
pub fn sanitize(id: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true;
    for char in id.chars() {
        if char.is_alphanumeric() {
            out.push(char);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}
