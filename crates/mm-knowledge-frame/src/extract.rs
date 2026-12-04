//! Deterministic entity/relation/unit extraction (P8 8.2).
//!
//! The extractor is deliberately rule-based: a fixed cue table maps a
//! sentence to a unit kind and fills the fields the paper's unit schema
//! names. A resident model may propose units, but its proposals enter
//! through the same grounding gate as these, so the rules are the floor,
//! never a privilege. Everything here is pure and deterministic, which is
//! what makes the golden model and the Python parity check meaningful.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::model::{Entity, Extraction};
use crate::source::{SourceIndex, Span};
use crate::unit::{content_words, has_denial, Citation, SemanticUnit, UnitKind, UnitOrigin};

/// Cues that classify a sentence.
const NEGATIVE_CUES: &[&str] = &[" not ", " never ", " no ", " none ", " cannot ", "n't "];
const EXCEPTION_CUES: &[&str] = &[" except ", " unless ", " however ", " but "];
const CONDITION_CUES: &[&str] = &[
    " if ",
    " when ",
    " must ",
    " requires ",
    " needed ",
    " only if ",
];
const MECHANISM_CUES: &[&str] = &[" by ", " through ", " via ", " using "];

/// Relation labels recognised in a sentence, in priority order.
const RELATION_CUES: &[(&str, &str)] = &[
    (" depends on ", "depends-on"),
    (" supersedes ", "supersedes"),
    (" validates ", "validates"),
    (" applies to ", "applies-to"),
    (" extends ", "extends"),
    (" contradicts ", "contradicts"),
    (" requires ", "requires"),
    (" owns ", "owns"),
    (" feeds ", "feeds"),
    (" mentions ", "mentions"),
];

/// Sentence-level extractor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extractor {
    /// Sentences shorter than this are not units (headings and tables).
    pub min_sentence_chars: usize,
    /// Longest quote stored on a citation.
    pub max_quote_chars: usize,
}

impl Default for Extractor {
    fn default() -> Self {
        Self {
            min_sentence_chars: 12,
            max_quote_chars: 400,
        }
    }
}

impl Extractor {
    /// Default thresholds.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Relaxed thresholds used when SelfLearn/TaskLearn reads a region
    /// again to close a coverage gap (never bypassing the gates).
    #[must_use]
    pub fn relaxed() -> Self {
        Self {
            min_sentence_chars: 8,
            max_quote_chars: 400,
        }
    }

    /// Extract over the whole corpus.
    #[must_use]
    pub fn extract(&self, index: &SourceIndex) -> Extraction {
        self.extract_regions(index, None)
    }

    /// Extract over `regions` (all when `None`).
    #[must_use]
    pub fn extract_regions(
        &self,
        index: &SourceIndex,
        regions: Option<&BTreeSet<String>>,
    ) -> Extraction {
        let entities = extract_entities(index, regions);
        let mut units = Vec::new();
        for region in &index.regions {
            if regions.is_some_and(|set| !set.contains(&region.id)) {
                continue;
            }
            for span in index.spans_of(&region.id) {
                units.extend(self.span_units(span, &entities));
            }
        }
        let mut entities = entities;
        for entity in &mut entities {
            entity.unit_ids = units
                .iter()
                .filter(|unit| mentions_entity(&unit.statement, entity))
                .map(|unit| unit.id.clone())
                .collect();
        }
        Extraction { entities, units }
    }

    /// Units of one region (used by incremental construct and by the
    /// learning stages when they revisit a region).
    #[must_use]
    pub fn units_for_region(
        &self,
        index: &SourceIndex,
        region_id: &str,
        entities: &[Entity],
    ) -> Vec<SemanticUnit> {
        index
            .spans_of(region_id)
            .into_iter()
            .flat_map(|span| self.span_units(span, entities))
            .collect()
    }

    /// Units of one span.
    fn span_units(&self, span: &Span, entities: &[Entity]) -> Vec<SemanticUnit> {
        let quote: String = span.text.chars().take(self.max_quote_chars).collect();
        split_sentences(&span.text)
            .into_iter()
            .filter(|sentence| sentence.chars().count() >= self.min_sentence_chars)
            .enumerate()
            .map(|(index, sentence)| {
                let kind = classify(&sentence);
                let relations = relations(&sentence, entities);
                SemanticUnit {
                    id: format!("unit:{}#{index}", span.id),
                    region_id: span.region_id.clone(),
                    statement: sentence.clone(),
                    properties: take(after_cue(
                        &sentence,
                        &[" is ", " are ", " means ", " has ", " stays "],
                    )),
                    mechanisms: take(after_cue(&sentence, MECHANISM_CUES)),
                    conditions: take(after_cue(&sentence, CONDITION_CUES)),
                    exceptions: take(after_cue(&sentence, EXCEPTION_CUES)),
                    relations,
                    citations: vec![Citation {
                        span_id: span.id.clone(),
                        region_id: span.region_id.clone(),
                        quote: quote.clone(),
                    }],
                    kind,
                    origin: UnitOrigin::Constructed,
                }
            })
            .collect()
    }
}

fn take(value: Option<String>) -> Vec<String> {
    value.into_iter().collect()
}

fn mentions_entity(statement: &str, entity: &Entity) -> bool {
    let lower = statement.to_lowercase();
    std::iter::once(&entity.name)
        .chain(entity.aliases.iter())
        .any(|name| lower.contains(&name.to_lowercase()))
}

/// Classify a sentence by its strongest cue.
#[must_use]
pub fn classify(sentence: &str) -> UnitKind {
    let padded = format!(" {} ", sentence.to_lowercase());
    if NEGATIVE_CUES.iter().any(|cue| padded.contains(cue)) || has_denial(sentence) {
        UnitKind::Negative
    } else if EXCEPTION_CUES.iter().any(|cue| padded.contains(cue)) {
        UnitKind::Exception
    } else if CONDITION_CUES.iter().any(|cue| padded.contains(cue)) {
        UnitKind::Condition
    } else if MECHANISM_CUES.iter().any(|cue| padded.contains(cue)) {
        UnitKind::Mechanism
    } else {
        UnitKind::Property
    }
}

fn after_cue(sentence: &str, cues: &[&str]) -> Option<String> {
    let padded = format!(" {} ", sentence.to_lowercase());
    let mut best: Option<(usize, &str)> = None;
    for cue in cues {
        if let Some(position) = padded.find(cue) {
            if best.is_none_or(|(current, _)| position < current) {
                best = Some((position, cue));
            }
        }
    }
    let (position, cue) = best?;
    let start = position + cue.len();
    let text: String = padded[start..]
        .chars()
        .take(120)
        .collect::<String>()
        .trim_end_matches(|char: char| char.is_whitespace() || matches!(char, '.' | ';' | ','))
        .to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn relations(sentence: &str, entities: &[Entity]) -> Vec<crate::unit::UnitRelation> {
    let lower = sentence.to_lowercase();
    let mentioned: Vec<&Entity> = entities
        .iter()
        .filter(|entity| mentions_entity(&lower, entity))
        .collect();
    if mentioned.len() < 2 {
        return Vec::new();
    }
    let label = RELATION_CUES
        .iter()
        .find(|(cue, _)| format!(" {lower} ").contains(cue))
        .map_or("mentions", |(_, label)| *label);
    let mut out = Vec::new();
    for left in mentioned.iter().take(3) {
        for right in mentioned.iter().take(3) {
            if left.id != right.id && out.len() < 3 {
                out.push(crate::unit::UnitRelation {
                    from: left.id.clone(),
                    to: right.id.clone(),
                    label: label.to_string(),
                });
            }
        }
    }
    out
}

/// Split prose into sentences (terminal punctuation followed by space).
#[must_use]
pub fn split_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut sentences = Vec::new();
    let mut current = String::new();
    for (index, char) in chars.iter().enumerate() {
        current.push(*char);
        if matches!(char, '.' | '!' | '?') {
            let next_is_break = chars.get(index + 1).is_none_or(|next| next.is_whitespace());
            if next_is_break {
                let trimmed = current.trim();
                if !trimmed.is_empty() {
                    sentences.push(trimmed.to_string());
                }
                current.clear();
            }
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        sentences.push(trimmed.to_string());
    }
    sentences
}

/// Entities: heading titles, `**bold**` terms, quoted terms, and acronyms.
///
/// Deliberately conservative: an entity the extractor cannot name
/// deterministically is not invented, it is left to SelfLearn to link.
#[must_use]
pub fn extract_entities(index: &SourceIndex, regions: Option<&BTreeSet<String>>) -> Vec<Entity> {
    let mut names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for region in &index.regions {
        if regions.is_some_and(|set| !set.contains(&region.id)) {
            continue;
        }
        add_name(&mut names, &region.title);
        for span in index.spans_of(&region.id) {
            for name in bold_terms(&span.text) {
                add_name(&mut names, &name);
            }
            for name in quoted_terms(&span.text) {
                add_name(&mut names, &name);
            }
            for name in acronyms(&span.text) {
                add_name(&mut names, &name);
            }
        }
    }
    names
        .into_iter()
        .map(|(slug, spellings)| {
            let name = spellings.iter().next().cloned().unwrap_or_default();
            Entity {
                id: format!("entity:{slug}"),
                name,
                aliases: spellings.into_iter().collect(),
                region_ids: Vec::new(),
                unit_ids: Vec::new(),
            }
        })
        .collect()
}

fn add_name(names: &mut BTreeMap<String, BTreeSet<String>>, name: &str) {
    let trimmed = name.trim();
    if trimmed.chars().count() < 2 || trimmed.chars().count() > 60 {
        return;
    }
    if !trimmed.chars().any(char::is_alphanumeric) {
        return;
    }
    let slug = trimmed
        .chars()
        .map(|char| {
            if char.is_alphanumeric() {
                char.to_lowercase().next().unwrap_or(char)
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    if slug.is_empty() {
        return;
    }
    names.entry(slug).or_default().insert(trimmed.to_string());
}

fn bold_terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("**") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("**") else {
            break;
        };
        out.push(after[..end].to_string());
        rest = &after[end + 2..];
    }
    out
}

fn quoted_terms(text: &str) -> Vec<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

fn acronyms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.split(|char: char| !char.is_ascii_alphanumeric()) {
        let is_acronym = word.len() >= 2
            && word.len() <= 6
            && word.chars().all(|char| char.is_ascii_uppercase());
        if is_acronym && !matches!(word, "A" | "I" | "OK") {
            out.push(word.to_string());
        }
    }
    out
}

/// Entities mentioned by `text` (case-insensitive, by name or alias).
#[must_use]
pub fn entities_in(text: &str, entities: &[Entity]) -> Vec<String> {
    let lower = text.to_lowercase();
    entities
        .iter()
        .filter(|entity| {
            std::iter::once(&entity.name)
                .chain(entity.aliases.iter())
                .any(|name| lower.contains(&name.to_lowercase()))
        })
        .map(|entity| entity.id.clone())
        .collect()
}

/// Content-word summary of a set of units (used by policy evidence).
#[must_use]
pub fn unit_terms(units: &[SemanticUnit]) -> BTreeSet<String> {
    units
        .iter()
        .flat_map(|unit| content_words(&unit.statement))
        .collect()
}
