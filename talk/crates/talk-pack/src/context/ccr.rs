//! Persistent CCR store and the RDF fold ledger.
//!
//! Folded originals live in a SQLite-backed Ogham CCR store. The fold ledger
//! (fold ID, session, summary) is stored as RDF in its own graph so recall
//! works after a restart. A configured store that cannot open fails boot.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, QuadPattern, Term};
use ::ogham::ccr::in_memory::InMemoryCcrStore;
use ::ogham::ccr::sqlite::SqliteCcrStore;
use ::ogham::ccr::CcrStore;

use crate::error::TalkError;
use crate::rdf::RdfStore;

/// Graph that holds the fold ledger. It is never exposed through VFS RDF views.
pub const CONTEXT_GRAPH: &str = "urn:talk:graph:context";
const FOLD_PREFIX: &str = "urn:talk:context:fold:";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const FOLD_TYPE: &str = "urn:talk:type:Fold";
const SESSION_PRED: &str = "urn:talk:session";
const SUMMARY_PRED: &str = "urn:talk:summary";

/// Folded originals kept forever by default (`retention = "keep_all"`).
const KEEP_ALL_TTL_SECONDS: u64 = u64::MAX / 4;

/// One fold ledger entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldEntry {
    pub id: String,
    pub session_id: String,
    pub summary: String,
}

/// Open the CCR store for the context service.
///
/// When persistence is configured (`reversible = true`) an unopenable store is
/// a clear error. No memory fallback is used in that case. When reversible is
/// false, an in-memory store is used for the life of the process.
pub fn open_ccr(
    path: &Path,
    reversible: bool,
    enabled: bool,
) -> Result<Option<Arc<dyn CcrStore>>, TalkError> {
    if !enabled {
        return Ok(None);
    }
    if !reversible {
        return Ok(Some(Arc::new(InMemoryCcrStore::unbounded())));
    }
    if path.as_os_str().is_empty() {
        return Err(TalkError::Config(
            "context.ccr_path is required when context.reversible = true".into(),
        ));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| {
                TalkError::Context(format!(
                    "cannot create CCR directory {}: {error}",
                    parent.display()
                ))
            })?;
        }
    }
    let store = SqliteCcrStore::open(path, KEEP_ALL_TTL_SECONDS).map_err(|error| {
        TalkError::Context(format!(
            "CCR store {} cannot open: {error}",
            path.display()
        ))
    })?;
    Ok(Some(Arc::new(store)))
}

/// Load the persisted fold ledger from RDF.
pub fn load_ledger(rdf: &RdfStore) -> Result<BTreeMap<String, FoldEntry>, TalkError> {
    let graph = GraphName::Iri(iri(CONTEXT_GRAPH)?);
    let quads = rdf
        .raw_store()
        .get(QuadPattern::new().with_graph(graph))
        .map_err(|error| TalkError::Rdf(error.to_string()))?;
    let mut entries: BTreeMap<String, FoldEntry> = BTreeMap::new();
    for quad in &quads {
        let Some(subject) = term_iri(&quad.subject) else {
            continue;
        };
        let Some(encoded) = subject.strip_prefix(FOLD_PREFIX) else {
            continue;
        };
        let id = decode_id(encoded);
        let entry = entries.entry(id.clone()).or_insert_with(|| FoldEntry {
            id,
            session_id: String::new(),
            summary: String::new(),
        });
        match quad.predicate.to_string().as_str() {
            SESSION_PRED => entry.session_id = term_literal(&quad.object).unwrap_or_default(),
            SUMMARY_PRED => entry.summary = term_literal(&quad.object).unwrap_or_default(),
            _ => {}
        }
    }
    Ok(entries)
}

/// Persist one fold ledger entry. Re-writing the same ID replaces its quads.
pub fn save_fold_entry(rdf: &RdfStore, entry: &FoldEntry) -> Result<(), TalkError> {
    let subject = format!("{FOLD_PREFIX}{}", encode_id(&entry.id));
    let graph = CONTEXT_GRAPH;
    let deletes: Vec<Quad> = {
        let pattern = QuadPattern::new()
            .with_subject(Term::Iri(iri(&subject)?))
            .with_graph(GraphName::Iri(iri(graph)?));
        rdf.raw_store()
            .get(pattern)
            .map_err(|error| TalkError::Rdf(error.to_string()))?
    };
    let inserts = vec![
        make_quad(&subject, RDF_TYPE, Term::Iri(iri(FOLD_TYPE)?), graph)?,
        make_quad(&subject, SESSION_PRED, Term::string(&entry.session_id), graph)?,
        make_quad(&subject, SUMMARY_PRED, Term::string(&entry.summary), graph)?,
    ];
    rdf.apply_quads_transactional(&deletes, &inserts)
}

fn decode_id(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'_' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (
                (bytes[index + 1] as char).to_digit(16),
                (bytes[index + 2] as char).to_digit(16),
            ) {
                out.push(((high << 4) | low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
            out.push(byte as char);
        } else {
            out.push_str(&format!("_{byte:02x}"));
        }
    }
    out
}

fn iri(value: &str) -> Result<Id, TalkError> {
    Id::new(value).map_err(|error| TalkError::Rdf(format!("bad IRI {value:?}: {error}")))
}

fn make_quad(
    subject: &str,
    predicate: &str,
    object: Term,
    graph: &str,
) -> Result<Quad, TalkError> {
    Ok(Quad {
        subject: Term::Iri(iri(subject)?),
        predicate: iri(predicate)?,
        object,
        graph: GraphName::Iri(iri(graph)?),
    })
}

fn term_iri(term: &Term) -> Option<String> {
    match term {
        Term::Iri(id) => Some(id.to_string()),
        _ => None,
    }
}

fn term_literal(term: &Term) -> Option<String> {
    match term {
        Term::Literal(literal) => Some(literal.value.clone()),
        _ => None,
    }
}
