//! Union RDF/XML export for the inspector (Phase 2).
//!
//! \"Main\" is the operator union: Being + Person + Topic blocks first, then
//! one block per non-empty subsystem graph in [`all_graphs`] order.
//! Deterministic truncation by graph order; the byte cap lives in
//! `[graph] inspector_max_bytes`.

use std::sync::Arc;

use crate::names::{self, all_graphs};
use crate::rdf_xml::{escape_xml, has_required_blocks};

/// Renders one quad as an RDF reification block whose subject, predicate,
/// graph, and IRI object are associated by resource URI (`rdf:resource` /
/// `rdf:nodeID`), not by escaped string text. Literal objects stay as
/// element text (with `xml:lang` / `rdf:datatype` when present).
fn render_quad(quad: &cubecast::core::model::Quad) -> String {
    use cubecast::core::model::{GraphName, Term};
    let graph = match &quad.graph {
        GraphName::Iri(id) => format!("<mm:graph rdf:resource=\"{}\"/>", escape_xml(id.as_str())),
        GraphName::BlankNode(id) => format!("<mm:graph rdf:nodeID=\"{}\"/>", escape_xml(id)),
        GraphName::Default => "<mm:graph rdf:resource=\"urn:mm:graph:default\"/>".to_owned(),
    };
    let subject = match &quad.subject {
        Term::Iri(id) => format!("<mm:subject rdf:resource=\"{}\"/>", escape_xml(id.as_str())),
        Term::BlankNode(id) => format!("<mm:subject rdf:nodeID=\"{}\"/>", escape_xml(id)),
        Term::Literal(literal) => {
            format!("<mm:subject>{}</mm:subject>", escape_xml(&literal.value))
        }
    };
    let predicate = format!(
        "<mm:predicate rdf:resource=\"{}\"/>",
        escape_xml(quad.predicate.as_str())
    );
    let object = match &quad.object {
        Term::Iri(id) => format!("<mm:object rdf:resource=\"{}\"/>", escape_xml(id.as_str())),
        Term::BlankNode(id) => format!("<mm:object rdf:nodeID=\"{}\"/>", escape_xml(id)),
        Term::Literal(literal) => {
            let mut attrs = String::new();
            if let Some(lang) = literal.language.as_deref() {
                attrs.push_str(&format!(" xml:lang=\"{}\"", escape_xml(lang)));
            }
            if let Some(datatype) = literal.datatype.as_ref() {
                attrs.push_str(&format!(
                    " rdf:datatype=\"{}\"",
                    escape_xml(datatype.as_str())
                ));
            }
            format!(
                "<mm:object{attrs}>{}</mm:object>",
                escape_xml(&literal.value)
            )
        }
    };
    format!("    <mm:Statement>\n      {graph}\n      {subject}\n      {predicate}\n      {object}\n    </mm:Statement>\n")
}

/// One header resource block. A present, non-blank value renders its value
/// element; an absent value renders a bare element, so no tuple is emitted
/// for a value that does not exist.
fn resource_block(about: &str, class: &str, property: &str, value: Option<&str>) -> String {
    match value.filter(|text| !text.trim().is_empty()) {
        Some(text) => format!(
            "  <mm:{class} rdf:about=\"{about}\">\n    <mm:{property}>{}</mm:{property}>\n  </mm:{class}>\n",
            escape_xml(text)
        ),
        None => format!("  <mm:{class} rdf:about=\"{about}\"/>\n"),
    }
}

/// Result of [`export_union`] / [`export_single`].
#[derive(Debug, Clone)]
pub struct GraphExport {
    /// Graph write revision the snapshot was taken at.
    pub rev: u64,
    /// Epoch milliseconds.
    pub at: u64,
    /// The `rdf:RDF` document.
    pub xml: String,
    /// True when the cap cut the document short.
    pub truncated: bool,
    /// Byte length of `xml`.
    pub bytes: usize,
    /// Quad total across all graphs.
    pub quads: usize,
    /// `Some(iri)` for a per-graph triple export, `None` for the union.
    pub graph: Option<String>,
}

/// Serializes the union snapshot.
///
/// `being_name` / `user_name` come from configuration; `topic` is the live
/// label. Absent values are omitted, never placeholders: a blank name or a
/// missing topic emits a bare resource element with no value triple, so the
/// document never carries sentinel literals or default-name strings.
#[must_use]
pub fn export_union(
    store: &Arc<dyn cubecast::core::rdf::RdfStore>,
    being_name: &str,
    user_name: &str,
    topic: Option<&str>,
    max_bytes: usize,
    rev: u64,
    at: u64,
) -> GraphExport {
    let mut xml = String::new();
    xml.push_str("<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:mm=\"urn:mm:\">\n");
    xml.push_str(&resource_block(
        names::BEING_SELF,
        "Being",
        "name",
        Some(being_name),
    ));
    xml.push_str(&resource_block(
        names::PERSON_USER,
        "Person",
        "name",
        Some(user_name),
    ));
    xml.push_str(&resource_block(
        names::TOPIC_CURRENT,
        "Topic",
        "label",
        topic,
    ));

    let mut quads_total = 0usize;
    let mut truncated = false;
    for graph in all_graphs() {
        let graph_name = crate::store::parse_graph(graph)
            .map_or(cubecast::core::model::GraphName::Default, |name| name);
        let quads = store
            .get(cubecast::core::model::QuadPattern::new().with_graph(graph_name))
            .unwrap_or_default();
        if quads.is_empty() {
            continue;
        }
        let mut rendered: Vec<String> = quads.iter().map(render_quad).collect();
        rendered.sort();
        quads_total += rendered.len();
        for block in rendered {
            if xml.len() + block.len() > max_bytes {
                truncated = true;
                break;
            }
            xml.push_str(&block);
        }
        if truncated {
            break;
        }
    }
    xml.push_str("</rdf:RDF>");
    // If even the identity blocks exceed the cap, report truncation.
    if xml.len() > max_bytes {
        truncated = true;
    }
    let bytes = xml.len();
    debug_assert!(has_required_blocks(&xml));
    GraphExport {
        rev,
        at,
        xml,
        truncated,
        bytes,
        quads: quads_total,
        graph: None,
    }
}

/// Strips the `urn:mm:` prefix for `mm:` element names; falls back to a
/// sanitized local part for foreign predicates so triple output stays valid
/// RDF/XML element names.
fn local_name(predicate: &str) -> String {
    let local = predicate
        .strip_prefix(crate::names::MM_NS)
        .unwrap_or_else(|| {
            predicate
                .rsplit(['/', '#', ':'])
                .next()
                .unwrap_or(predicate)
        });
    let cleaned: String = local
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ch == '_' || ch == '-' || ch == '.' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "property".to_owned()
    } else {
        cleaned
    }
}

/// Renders one literal object body with `xml:lang` / `rdf:datatype`.
fn literal_body(literal: &cubecast::core::model::Literal) -> (String, String) {
    let mut attrs = String::new();
    if let Some(lang) = literal.language.as_deref() {
        attrs.push_str(&format!(" xml:lang=\"{}\"", escape_xml(lang)));
    }
    if let Some(datatype) = literal.datatype.as_ref() {
        attrs.push_str(&format!(
            " rdf:datatype=\"{}\"",
            escape_xml(datatype.as_str())
        ));
    }
    (attrs, escape_xml(&literal.value))
}

/// Serializes one named graph only, as plain triples:
/// `<rdf:Description rdf:about="s">` with one `mm:pred` child per triple.
/// No `mm:Statement` reification, no cross-graph mixing. Deterministic:
/// subjects sorted, predicates sorted per subject.
#[must_use]
pub fn export_single(
    store: &Arc<dyn cubecast::core::rdf::RdfStore>,
    graph_iri: &str,
    max_bytes: usize,
    rev: u64,
    at: u64,
) -> GraphExport {
    use std::collections::BTreeMap;
    let mut xml = String::new();
    xml.push_str("<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:mm=\"urn:mm:\">\n");
    let graph_name = crate::store::parse_graph(graph_iri)
        .map_or(cubecast::core::model::GraphName::Default, |name| name);
    let quads = store
        .get(cubecast::core::model::QuadPattern::new().with_graph(graph_name))
        .unwrap_or_default();
    // Group predicate-object pairs by subject key.
    let mut subjects: BTreeMap<String, (String, Vec<(String, String)>)> = BTreeMap::new();
    for quad in &quads {
        use cubecast::core::model::Term;
        let (key, open) = match &quad.subject {
            Term::Iri(id) => (
                format!("iri:{}", id.as_str()),
                format!(
                    "  <rdf:Description rdf:about=\"{}\">\n",
                    escape_xml(id.as_str())
                ),
            ),
            Term::BlankNode(id) => (
                format!("bnode:{id}"),
                format!("  <rdf:Description rdf:nodeID=\"{}\">\n", escape_xml(id)),
            ),
            Term::Literal(literal) => (
                format!("literal:{}", literal.value),
                "  <rdf:Description>\n".to_owned(),
            ),
        };
        let pred = local_name(quad.predicate.as_str());
        let body = match &quad.object {
            Term::Iri(id) => format!(
                "    <mm:{pred} rdf:resource=\"{}\"/>\n",
                escape_xml(id.as_str())
            ),
            Term::BlankNode(id) => format!("    <mm:{pred} rdf:nodeID=\"{}\"/>\n", escape_xml(id)),
            Term::Literal(literal) => {
                let (attrs, text) = literal_body(literal);
                format!("    <mm:{pred}{attrs}>{text}</mm:{pred}>\n")
            }
        };
        subjects
            .entry(key)
            .or_insert((open, Vec::new()))
            .1
            .push((pred, body));
    }
    let quads_total = quads.len();
    let mut truncated = false;
    // Sort predicate bodies per subject for determinism.
    let mut blocks: Vec<String> = Vec::new();
    for (_, (open, mut pairs)) in subjects {
        pairs.sort();
        let mut block = open;
        for (_, body) in pairs {
            block.push_str(&body);
        }
        block.push_str("  </rdf:Description>\n");
        blocks.push(block);
    }
    blocks.sort();
    for block in blocks {
        if xml.len() + block.len() > max_bytes {
            truncated = true;
            break;
        }
        xml.push_str(&block);
    }
    // Empty graph still yields a valid empty `rdf:RDF` document.
    xml.push_str("</rdf:RDF>");
    if xml.len() > max_bytes {
        truncated = true;
    }
    let bytes = xml.len();
    GraphExport {
        rev,
        at,
        xml,
        truncated,
        bytes,
        quads: quads_total,
        graph: Some(graph_iri.to_owned()),
    }
}

/// Per-graph quad counts in [`all_graphs`] order, skipping empty graphs.
#[must_use]
pub fn list_graphs(store: &Arc<dyn cubecast::core::rdf::RdfStore>) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for graph in all_graphs() {
        let name = crate::store::parse_graph(graph)
            .map_or(cubecast::core::model::GraphName::Default, |name| name);
        let count = store
            .get(cubecast::core::model::QuadPattern::new().with_graph(name))
            .map(|quads| quads.len())
            .unwrap_or(0);
        if count > 0 {
            out.push(((*graph).to_owned(), count));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GraphEngine;

    #[test]
    fn union_round_trips_through_required_blocks() {
        let engine = GraphEngine::in_memory().unwrap();
        let seed = crate::seed::BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let topic = engine.topic_label().unwrap();
        let export = export_union(
            engine.store(),
            "Test Being",
            "Test User",
            topic.as_deref(),
            262_144,
            engine.graph_revision(),
            0,
        );
        assert!(has_required_blocks(&export.xml));
        assert!(!export.truncated);
        assert!(export.quads >= 7);
    }

    #[test]
    fn absent_values_emit_no_tuples() {
        let engine = GraphEngine::in_memory().unwrap();
        let seed = crate::seed::BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let export = export_union(
            engine.store(),
            "  ",
            "",
            None,
            262_144,
            engine.graph_revision(),
            0,
        );
        assert!(!export.xml.contains("<mm:name>"));
        assert!(!export.xml.contains("<mm:label>"));
        assert!(!export.xml.contains(names::TOPIC_NONE_SENTINEL));
        assert!(!export.xml.contains("&lt;None&gt;"));
        // The resource blocks stay for the required-block gate.
        assert!(has_required_blocks(&export.xml));
    }

    #[test]
    fn oversized_graph_sets_truncated() {
        let engine = GraphEngine::in_memory().unwrap();
        let seed = crate::seed::BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let export = export_union(engine.store(), "Test Being", "Test User", None, 10, 0, 0);
        assert!(export.truncated);
    }

    #[test]
    fn quads_associate_by_resource_uri_not_strings() {
        let engine = GraphEngine::in_memory().unwrap();
        let seed = crate::seed::BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let export = export_union(
            engine.store(),
            "Test Being",
            "Test User",
            None,
            262_144,
            0,
            0,
        );
        // Conversation participant is an IRI object: must be a resource link.
        assert!(
            export
                .xml
                .contains("<mm:subject rdf:resource=\"urn:mm:conversation:current\"/>"),
            "{xml}",
            xml = export.xml
        );
        assert!(
            export
                .xml
                .contains("<mm:object rdf:resource=\"urn:mm:being:self\"/>"),
            "{xml}",
            xml = export.xml
        );
        assert!(
            export
                .xml
                .contains("<mm:predicate rdf:resource=\"urn:mm:participant\"/>"),
            "{xml}",
            xml = export.xml
        );
        assert!(
            export
                .xml
                .contains("<mm:graph rdf:resource=\"urn:mm:graph:conversation\"/>"),
            "{xml}",
            xml = export.xml
        );
        // Literal objects stay as text without N-Triples quoting/escaping.
        assert!(
            export.xml.contains("<mm:object>active</mm:object>"),
            "{xml}",
            xml = export.xml
        );
        // No stringified-term leakage: angle brackets or quoted literals as text.
        assert!(
            !export.xml.contains("&lt;urn:mm:"),
            "{xml}",
            xml = export.xml
        );
        assert!(
            !export.xml.contains("&quot;active&quot;"),
            "{xml}",
            xml = export.xml
        );
        assert!(
            !export.xml.contains("<mm:subject>&lt;"),
            "{xml}",
            xml = export.xml
        );
        assert!(
            !export.xml.contains("<mm:object>&quot;"),
            "{xml}",
            xml = export.xml
        );
    }

    #[test]
    fn truncation_is_deterministic() {
        let engine = GraphEngine::in_memory().unwrap();
        let seed = crate::seed::BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let first = export_union(engine.store(), "B", "U", None, 512, 1, 1);
        let second = export_union(engine.store(), "B", "U", None, 512, 1, 1);
        assert_eq!(first.xml, second.xml);
    }

    #[test]
    fn single_graph_renders_triples_not_statements() {
        let engine = GraphEngine::in_memory().unwrap();
        let seed = crate::seed::BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let export = export_single(
            engine.store(),
            crate::names::graphs::IDENTITY,
            262_144,
            0,
            0,
        );
        assert_eq!(
            export.graph.as_deref(),
            Some(crate::names::graphs::IDENTITY)
        );
        assert_eq!(export.quads, 2);
        assert!(
            !export.xml.contains("mm:Statement"),
            "{xml}",
            xml = export.xml
        );
        assert!(
            export
                .xml
                .contains("<rdf:Description rdf:about=\"urn:mm:being:self\">"),
            "{xml}",
            xml = export.xml
        );
        assert!(
            export.xml.contains("<mm:name>Test Being</mm:name>"),
            "{xml}",
            xml = export.xml
        );
    }

    #[test]
    fn list_graphs_skips_empty_graphs() {
        let engine = GraphEngine::in_memory().unwrap();
        let seed = crate::seed::BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let listed = list_graphs(engine.store());
        assert!(listed
            .iter()
            .any(|(graph, _)| graph == crate::names::graphs::IDENTITY));
        assert!(listed
            .iter()
            .any(|(graph, _)| graph == crate::names::graphs::CONVERSATION));
        // Memory starts empty: omitted from the picker.
        assert!(!listed
            .iter()
            .any(|(graph, _)| graph == crate::names::graphs::MEMORY));
    }
}
