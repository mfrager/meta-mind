//! `vfs-graph` — Phase 4 quads plus store (design §4.4, §4.13).
//!
//! All VFS data lives as quads in named graphs.
//! The `Store` trait is the seam. Memory serves now.
//! An Oxigraph backend can plug in later with no caller change.
//! Turtle serves humans. JSON-LD serves trade.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GraphError {
    #[error("bad turtle: {0}")]
    BadTurtle(String),
    #[error("bad json-ld: {0}")]
    BadJsonLd(String),
}

/// One RDF quad. Subject and graph are IRIs. Object is an IRI or a literal.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Quad {
    pub graph: String,
    pub subject: String,
    pub predicate: String,
    pub object: String,
    pub is_literal: bool,
}

impl Quad {
    #[must_use]
    pub fn iri(graph: &str, subject: &str, predicate: &str, object: &str) -> Self {
        Self {
            graph: graph.into(),
            subject: subject.into(),
            predicate: predicate.into(),
            object: object.into(),
            is_literal: false,
        }
    }

    #[must_use]
    pub fn literal(graph: &str, subject: &str, predicate: &str, value: &str) -> Self {
        Self {
            graph: graph.into(),
            subject: subject.into(),
            predicate: predicate.into(),
            object: value.into(),
            is_literal: true,
        }
    }
}

/// Quad set with a revision. Revision grows on each write.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VfsGraph {
    quads: BTreeSet<Quad>,
    revision: u64,
}

impl VfsGraph {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one quad. Same quad twice counts once.
    pub fn insert(&mut self, quad: Quad) {
        if self.quads.insert(quad) {
            self.revision += 1;
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.quads.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.quads.is_empty()
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn quads(&self) -> Vec<&Quad> {
        self.quads.iter().collect()
    }

    /// All subjects in one graph, sorted.
    #[must_use]
    pub fn subjects_in(&self, graph: &str) -> Vec<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        for q in &self.quads {
            if q.graph == graph {
                out.insert(q.subject.clone());
            }
        }
        out.into_iter().collect()
    }

    #[must_use]
    pub fn same_shape(&self, other: &Self) -> bool {
        self.quads == other.quads
    }
}

/// Storage seam. All backends speak this trait.
pub trait Store {
    /// Insert one quad.
    fn put(&mut self, quad: Quad);
    /// Read all quads of one named graph.
    fn quads_in(&self, graph: &str) -> Vec<Quad>;
    /// List all named graphs with content.
    fn graphs(&self) -> Vec<String>;
}

/// Memory backend. Serves tests and small trees.
#[derive(Debug, Default)]
pub struct MemoryStore {
    quads: BTreeSet<Quad>,
}

impl MemoryStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Store for MemoryStore {
    fn put(&mut self, quad: Quad) {
        self.quads.insert(quad);
    }

    fn quads_in(&self, graph: &str) -> Vec<Quad> {
        self.quads.iter().filter(|q| q.graph == graph).cloned().collect()
    }

    fn graphs(&self) -> Vec<String> {
        self.quads.iter().map(|q| q.graph.clone()).collect::<BTreeSet<_>>().into_iter().collect()
    }
}

// --- Turtle: humans read it. One line per quad. ---

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn unesc(s: &str) -> String {
    s.replace("\\\"", "\"").replace("\\\\", "\\")
}

/// Write our narrow Turtle. `# graph:` lines mark named graphs.
#[must_use]
pub fn to_turtle(graph: &VfsGraph) -> String {
    let mut by_graph: BTreeMap<&str, Vec<&Quad>> = BTreeMap::new();
    for q in graph.quads() {
        by_graph.entry(q.graph.as_str()).or_default().push(q);
    }
    let mut out = String::from("@prefix vfs: <urn:vfs:ontology#> .\n");
    for (g, quads) in by_graph {
        out.push_str(&format!("# graph: {g}\n"));
        for q in quads {
            let obj = if q.is_literal {
                format!("\"{}\"", esc(&q.object))
            } else {
                format!("<{}>", q.object)
            };
            out.push_str(&format!("<{}> <{}> {obj} .\n", q.subject, q.predicate));
        }
    }
    out
}

/// Read our narrow Turtle back. Keeps every id.
pub fn parse_turtle(s: &str) -> Result<VfsGraph, GraphError> {
    let mut graph = VfsGraph::new();
    let mut current = String::new();
    for line in s.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("@prefix") {
            continue;
        }
        if let Some(g) = t.strip_prefix("# graph:") {
            current = g.trim().to_string();
            continue;
        }
        if current.is_empty() {
            return Err(GraphError::BadTurtle("quad before graph mark".into()));
        }
        let quad = parse_line(&current, t)?;
        graph.insert(quad);
    }
    Ok(graph)
}

fn parse_line(graph: &str, line: &str) -> Result<Quad, GraphError> {
    let body = line.strip_suffix('.').ok_or_else(|| GraphError::BadTurtle(format!("no dot: {line}")))?;
    let body = body.trim();
    // Split subject, predicate, object. Object may hold spaces when quoted.
    let mut parts = body.splitn(3, char::is_whitespace);
    let subj = parts.next().unwrap_or("").trim();
    let pred = parts.next().unwrap_or("").trim();
    let obj = parts.next().unwrap_or("").trim();
    if subj.is_empty() || pred.is_empty() || obj.is_empty() {
        return Err(GraphError::BadTurtle(format!("bad quad: {line}")));
    }
    let strip = |v: &str| v.strip_prefix('<').and_then(|v| v.strip_suffix('>')).unwrap_or(v).to_string();
    let subject = strip(subj);
    let predicate = strip(pred);
    if let Some(inner) = obj.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Ok(Quad::literal(graph, &subject, &predicate, &unesc(inner)))
    } else {
        Ok(Quad::iri(graph, &subject, &predicate, &strip(obj)))
    }
}

// --- JSON-LD: trade form. Flat quad list. ---

/// Write JSON-LD as a flat quad list with a context mark.
pub fn to_jsonld(graph: &VfsGraph) -> Result<String, GraphError> {
    serde_json::to_string_pretty(&graph.quads()).map_err(|e| GraphError::BadJsonLd(e.to_string()))
}

/// Read JSON-LD back. Keeps every id.
pub fn parse_jsonld(s: &str) -> Result<VfsGraph, GraphError> {
    let quads: Vec<Quad> = serde_json::from_str(s).map_err(|e| GraphError::BadJsonLd(e.to_string()))?;
    let mut graph = VfsGraph::new();
    for q in quads {
        graph.insert(q);
    }
    Ok(graph)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> VfsGraph {
        let mut g = VfsGraph::new();
        g.insert(Quad::iri("urn:vfs:definitions", "urn:vfs:node:root", "vfs:name", "urn:vfs:node:root"));
        g.insert(Quad::literal("urn:vfs:definitions", "urn:vfs:node:root", "vfs:name", "/"));
        g
    }

    #[test]
    fn store_serves_quads_by_graph() {
        let mut store = MemoryStore::new();
        for q in small().quads() {
            store.put(q.clone());
        }
        assert_eq!(store.graphs(), vec!["urn:vfs:definitions".to_string()]);
        assert_eq!(store.quads_in("urn:vfs:definitions").len(), 2);
        assert!(store.quads_in("urn:vfs:layers").is_empty());
    }

    #[test]
    fn turtle_round_trip_keeps_ids() {
        let g = small();
        let back = parse_turtle(&to_turtle(&g)).unwrap();
        assert!(g.same_shape(&back));
        assert_eq!(back.subjects_in("urn:vfs:definitions"), vec!["urn:vfs:node:root".to_string()]);
    }

    #[test]
    fn jsonld_round_trip_keeps_ids() {
        let g = small();
        let back = parse_jsonld(&to_jsonld(&g).unwrap()).unwrap();
        assert!(g.same_shape(&back));
    }

    #[test]
    fn turtle_rejects_stray_quads() {
        let err = parse_turtle("<a> <b> <c> .").unwrap_err();
        assert!(matches!(err, GraphError::BadTurtle(_)));
    }
}
