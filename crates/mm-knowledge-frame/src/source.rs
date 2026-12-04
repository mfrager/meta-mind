//! Source ingestion: documents → regions → spans with stable ids (P8 8.1).
//!
//! A *region* is a structural unit of the source (a markdown section today;
//! the partitioner is the only thing that needs to change for PDF/HTML
//! clauses). A *span* is a citable passage: one paragraph inside a region.
//!
//! Span ids embed a hash of the span text, so an untouched sentence keeps
//! its id across source revisions while an edited one loses it. That is what
//! lets a stale model be detected by id rather than by re-reading prose.
//! The partitioner is deterministic and mirrored by the Python extraction
//! script in [`crate::ingest`] so extraction can run out-of-process without
//! changing ids (P8 runtime increment).

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One source document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceDoc {
    /// Stable document id (`spec.md`).
    pub id: String,
    /// Human title.
    pub title: String,
    /// Raw text (markdown for v1).
    pub text: String,
}

/// One authoritative source and its version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceCorpus {
    /// Source id (`retention-spec`).
    pub source_id: String,
    /// Source version (`2026-11-30`). Advanced by the operator, never by a
    /// frame.
    pub version: String,
    /// Documents in order.
    pub docs: Vec<SourceDoc>,
}

impl SourceCorpus {
    /// Build a corpus, rejecting duplicate document ids.
    pub fn new(
        source_id: impl Into<String>,
        version: impl Into<String>,
        docs: Vec<SourceDoc>,
    ) -> Result<Self, SourceError> {
        let corpus = Self {
            source_id: source_id.into(),
            version: version.into(),
            docs,
        };
        let mut seen = std::collections::BTreeSet::new();
        for doc in &corpus.docs {
            if !seen.insert(doc.id.clone()) {
                return Err(SourceError::DuplicateDoc(doc.id.clone()));
            }
        }
        if corpus.docs.is_empty() {
            return Err(SourceError::EmptyCorpus);
        }
        Ok(corpus)
    }
}

/// Ingestion failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    /// Two documents share an id.
    #[error("duplicate source document `{0}`")]
    DuplicateDoc(String),
    /// A corpus needs at least one document.
    #[error("source corpus is empty")]
    EmptyCorpus,
}

/// Document metadata (never the text; the index is the only holder).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocMeta {
    /// Document id.
    pub id: String,
    /// Document title.
    pub title: String,
    /// Character count.
    pub chars: usize,
}

/// One citable passage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// Stable span id (`span:spec.md#3.1.a1b2c3d4`).
    pub id: String,
    /// Owning document.
    pub doc: String,
    /// Owning region.
    pub region_id: String,
    /// 0-based ordinal inside the region.
    pub ordinal: u32,
    /// Byte offset of the passage start in the document.
    pub start: usize,
    /// Byte offset of the passage end in the document.
    pub end: usize,
    /// Passage text (trimmed; lines joined by a single space).
    pub text: String,
}

/// One structural region of a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    /// Stable region id (`region:spec.md#3-retention`).
    pub id: String,
    /// Owning document.
    pub doc: String,
    /// Region title (heading text, or `(preamble)`).
    pub title: String,
    /// Global ordinal across the corpus (stable while headings are).
    pub ordinal: u32,
    /// Span ids, in reading order.
    pub span_ids: Vec<String>,
}

impl Region {
    /// Character weight used by the activation budget.
    #[must_use]
    pub fn chars(&self, index: &SourceIndex) -> usize {
        self.span_ids
            .iter()
            .filter_map(|id| index.span(id))
            .map(|span| span.text.chars().count())
            .sum()
    }
}

/// Deterministic partition of a corpus into regions and spans.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceIndex {
    /// Source id.
    pub source_id: String,
    /// Source version at ingestion.
    pub version: String,
    /// Documents.
    pub docs: Vec<DocMeta>,
    /// Regions in reading order.
    pub regions: Vec<Region>,
    /// Spans by id.
    pub spans: BTreeMap<String, Span>,
    /// Hash over `(doc id, doc text)`; the staleness key.
    pub content_hash: String,
}

impl SourceIndex {
    /// Partition a corpus. Idempotent and order-stable.
    pub fn build(corpus: &SourceCorpus) -> Result<Self, SourceError> {
        if corpus.docs.is_empty() {
            return Err(SourceError::EmptyCorpus);
        }
        let mut docs = Vec::new();
        let mut regions: Vec<Region> = Vec::new();
        let mut spans: BTreeMap<String, Span> = BTreeMap::new();
        let mut hasher = Sha256::new();
        for doc in &corpus.docs {
            if docs.iter().any(|meta: &DocMeta| meta.id == doc.id) {
                return Err(SourceError::DuplicateDoc(doc.id.clone()));
            }
            hasher.update(doc.id.as_bytes());
            hasher.update(b"\0");
            hasher.update(doc.text.as_bytes());
            hasher.update(b"\0");
            docs.push(DocMeta {
                id: doc.id.clone(),
                title: doc.title.clone(),
                chars: doc.text.chars().count(),
            });
            partition_doc(doc, &mut regions, &mut spans);
        }
        Ok(Self {
            source_id: corpus.source_id.clone(),
            version: corpus.version.clone(),
            docs,
            regions,
            spans,
            content_hash: hex(&hasher.finalize()),
        })
    }

    /// Region by id.
    #[must_use]
    pub fn region(&self, id: &str) -> Option<&Region> {
        self.regions.iter().find(|region| region.id == id)
    }

    /// Span by id.
    #[must_use]
    pub fn span(&self, id: &str) -> Option<&Span> {
        self.spans.get(id)
    }

    /// Spans of a region, in reading order.
    #[must_use]
    pub fn spans_of(&self, region_id: &str) -> Vec<&Span> {
        self.region(region_id)
            .map(|region| {
                region
                    .span_ids
                    .iter()
                    .filter_map(|id| self.spans.get(id))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Region containing a span.
    #[must_use]
    pub fn region_of_span(&self, span_id: &str) -> Option<&Region> {
        self.span(span_id)
            .and_then(|span| self.region(&span.region_id))
    }

    /// Every span id, sorted (the reliable span set for Q7 audits).
    #[must_use]
    pub fn span_ids(&self) -> std::collections::BTreeSet<String> {
        self.spans.keys().cloned().collect()
    }

    /// Total character weight of the corpus.
    #[must_use]
    pub fn chars(&self) -> usize {
        self.spans
            .values()
            .map(|span| span.text.chars().count())
            .sum()
    }
}

fn partition_doc(doc: &SourceDoc, regions: &mut Vec<Region>, spans: &mut BTreeMap<String, Span>) {
    let mut used_slugs: HashMap<String, u32> = HashMap::new();
    let mut current: Option<usize> = None;
    let mut paragraph = String::new();
    let mut paragraph_start = 0usize;
    let mut offset = 0usize;

    for line in doc.text.split('\n') {
        let line_start = offset;
        offset += line.len() + 1;
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            flush_paragraph(
                doc,
                current,
                &mut paragraph,
                paragraph_start,
                line_start,
                regions,
                spans,
            );
            let title = trimmed.trim_start_matches('#').trim().to_string();
            let title = if title.is_empty() {
                "(untitled)".to_string()
            } else {
                title
            };
            regions.push(Region {
                id: region_id(doc, &title, &mut used_slugs),
                doc: doc.id.clone(),
                title,
                ordinal: regions.len() as u32,
                span_ids: Vec::new(),
            });
            current = Some(regions.len() - 1);
            continue;
        }
        if trimmed.is_empty() {
            flush_paragraph(
                doc,
                current,
                &mut paragraph,
                paragraph_start,
                line_start,
                regions,
                spans,
            );
            continue;
        }
        if paragraph.is_empty() {
            paragraph_start = line_start;
            paragraph.push_str(trimmed);
        } else {
            paragraph.push(' ');
            paragraph.push_str(trimmed);
        }
    }
    flush_paragraph(
        doc,
        current,
        &mut paragraph,
        paragraph_start,
        offset,
        regions,
        spans,
    );
}

#[allow(clippy::too_many_arguments)]
fn flush_paragraph(
    doc: &SourceDoc,
    current: Option<usize>,
    paragraph: &mut String,
    start: usize,
    end: usize,
    regions: &mut Vec<Region>,
    spans: &mut BTreeMap<String, Span>,
) {
    if paragraph.is_empty() {
        return;
    }
    let text = paragraph.clone();
    paragraph.clear();
    let region_index = if let Some(index) = current {
        index
    } else {
        // Content before the first heading is its own region.
        let mut slugs = HashMap::new();
        regions.push(Region {
            id: region_id(doc, "(preamble)", &mut slugs),
            doc: doc.id.clone(),
            title: "(preamble)".into(),
            ordinal: regions.len() as u32,
            span_ids: Vec::new(),
        });
        regions.len() - 1
    };
    let region = &mut regions[region_index];
    let ordinal = region.span_ids.len() as u32;
    let id = format!(
        "span:{}#{}.{}.{}",
        doc.id,
        region.ordinal,
        ordinal,
        &short_hash(&text)
    );
    spans.insert(
        id.clone(),
        Span {
            id: id.clone(),
            doc: doc.id.clone(),
            region_id: region.id.clone(),
            ordinal,
            start,
            end,
            text,
        },
    );
    region.span_ids.push(id);
}

fn region_id(doc: &SourceDoc, title: &str, used: &mut HashMap<String, u32>) -> String {
    let slug = slugify(title);
    let count = used.entry(slug.clone()).or_insert(0);
    *count += 1;
    if *count == 1 {
        format!("region:{}#{}", doc.id, slug)
    } else {
        format!("region:{}#{}-{}", doc.id, slug, count)
    }
}

fn slugify(title: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = true;
    for char in title.chars().flat_map(char::to_lowercase) {
        if char.is_alphanumeric() {
            slug.push(char);
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "section".into()
    } else {
        trimmed.chars().take(60).collect()
    }
}

fn short_hash(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
        .chars()
        .take(8)
        .collect()
}

/// Hex-encode bytes.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Content address of a passage or artifact (`sha256:<hex>`).
///
/// Evidence and citations name bytes by hash so a reload can reject a
/// record whose text drifted (S12-style check).
#[derive(Debug, Clone, Copy)]
pub struct ContentHash;

impl ContentHash {
    /// `sha256:`-prefixed hash of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> String {
        format!("sha256:{}", hex(&Sha256::digest(bytes)))
    }

    /// Hash of a passage.
    #[must_use]
    pub fn of_text(text: &str) -> String {
        Self::of(text.as_bytes())
    }
}

/// Deterministic token estimate (4 characters per token, rounded up).
///
/// The budget must be comparable across runs and independent of a tokenizer
/// version; the activation budget is a guard-rail, not a billing figure.
#[must_use]
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}
