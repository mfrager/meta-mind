//! RDF mapping for the semantic data tree in `urn:talk:graph:data`.

use std::collections::{BTreeMap, BTreeSet};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, QuadPattern, Term};

use crate::data::paths::{parse_path, percent_encode_segment};
use crate::data::tree::{DataTree, TreeNode};
use crate::error::TalkError;
use crate::rdf::RdfStore;
use crate::runtime::DataNodeKind;

pub const DATA_GRAPH: &str = "urn:talk:graph:data";
const ROOT_IRI: &str = "urn:talk:data:root";
const META_IRI: &str = "urn:talk:meta:data";
const NODE_PREFIX: &str = "urn:talk:data:";

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const DATA_NODE_TYPE: &str = "urn:talk:type:DataNode";
const DATA_META_TYPE: &str = "urn:talk:type:DataMeta";
const KIND: &str = "urn:talk:kind";
const NAME: &str = "urn:talk:name";
const PARENT: &str = "urn:talk:parent";
const PATH: &str = "urn:talk:path";
const VALUE: &str = "urn:talk:value";
const DATATYPE: &str = "urn:talk:datatype";
const DESCRIPTION: &str = "urn:talk:description";
const ORDER: &str = "urn:talk:order";
const UPDATED_REVISION: &str = "urn:talk:updated_revision";
const PROTECTED: &str = "urn:talk:protected";
const DATA_REVISION: &str = "urn:talk:data_revision";
const SCHEMA_VERSION: &str = "urn:talk:schema_version";
const BOOTSTRAP_VERSION: &str = "urn:talk:bootstrap_version";

/// Persisted metadata for the data graph.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataMeta {
    pub revision: u64,
    pub schema_version: Option<String>,
    pub bootstrap_version: Option<String>,
}

/// Internal resource IRI for one dotted path. The empty path is the root.
#[must_use]
pub fn node_iri(path: &str) -> String {
    if path.is_empty() {
        return ROOT_IRI.to_string();
    }
    let encoded = path
        .split('.')
        .map(percent_encode_segment)
        .collect::<Vec<_>>()
        .join("/");
    format!("{NODE_PREFIX}{encoded}")
}

/// Parent path of a validated dotted path. Top-level paths have the root.
#[must_use]
pub fn parent_path(path: &str) -> &str {
    match path.rsplit_once('.') {
        Some((parent, _)) => parent,
        None => "",
    }
}

/// Read every quad in the dedicated data graph.
pub fn read_graph_quads(rdf: &RdfStore) -> Result<Vec<Quad>, TalkError> {
    let graph = GraphName::Iri(iri(DATA_GRAPH)?);
    rdf.raw_store()
        .get(QuadPattern::new().with_graph(graph))
        .map_err(|error| TalkError::Rdf(error.to_string()))
}

/// Load the semantic tree and metadata from RDF.
pub fn load(rdf: &RdfStore) -> Result<(DataTree, DataMeta), TalkError> {
    let quads = read_graph_quads(rdf)?;
    parse_graph(&quads)
}

/// Parse one data-graph quad set into a tree and metadata.
pub fn parse_graph(quads: &[Quad]) -> Result<(DataTree, DataMeta), TalkError> {
    let mut tree = DataTree::new();
    let mut meta = DataMeta::default();

    let mut node_subjects: BTreeSet<String> = BTreeSet::new();
    for quad in quads {
        let subject = term_iri(&quad.subject);
        let predicate = quad.predicate.to_string();
        if subject.as_deref() == Some(META_IRI) {
            if predicate == DATA_REVISION {
                if let Some(text) = term_literal(&quad.object) {
                    meta.revision = text.parse().unwrap_or(0);
                }
            } else if predicate == SCHEMA_VERSION {
                meta.schema_version = term_literal(&quad.object);
            } else if predicate == BOOTSTRAP_VERSION {
                meta.bootstrap_version = term_literal(&quad.object);
            }
            continue;
        }
        if predicate == RDF_TYPE && term_iri(&quad.object).as_deref() == Some(DATA_NODE_TYPE) {
            if let Some(subject) = subject {
                node_subjects.insert(subject);
            }
        }
    }

    #[derive(Default)]
    struct Parts {
        kind: Option<DataNodeKind>,
        value: Option<String>,
        datatype: Option<String>,
        description: Option<String>,
        order: Option<i64>,
        revision: Option<u64>,
        protected: bool,
    }

    let mut parts: BTreeMap<String, Parts> = BTreeMap::new();
    for subject in &node_subjects {
        parts.entry(subject.clone()).or_default();
    }
    for quad in quads {
        let Some(subject) = term_iri(&quad.subject) else {
            continue;
        };
        let Some(entry) = parts.get_mut(&subject) else {
            continue;
        };
        let predicate = quad.predicate.to_string();
        match predicate.as_str() {
            KIND => {
                entry.kind = match term_literal(&quad.object).as_deref() {
                    Some("directory") => Some(DataNodeKind::Directory),
                    Some("value") => Some(DataNodeKind::Value),
                    _ => None,
                };
            }
            VALUE => entry.value = term_literal(&quad.object),
            DATATYPE => entry.datatype = term_literal(&quad.object),
            DESCRIPTION => entry.description = term_literal(&quad.object),
            ORDER => {
                entry.order = term_literal(&quad.object).and_then(|text| text.parse().ok());
            }
            UPDATED_REVISION => {
                entry.revision = term_literal(&quad.object).and_then(|text| text.parse().ok());
            }
            PROTECTED => {
                entry.protected = term_literal(&quad.object).as_deref() == Some("true");
            }
            _ => {}
        }
    }

    for (subject, entry) in parts {
        let kind = entry.kind.ok_or_else(|| {
            TalkError::Data(format!("data node {subject} has no valid kind"))
        })?;
        let default_datatype = if kind == DataNodeKind::Value {
            "xsd:string".to_string()
        } else {
            String::new()
        };
        let node = TreeNode {
            kind,
            value: entry.value,
            datatype: entry.datatype.unwrap_or(default_datatype),
            description: entry.description,
            order: entry.order,
            revision: entry.revision.unwrap_or(0),
            protected: entry.protected,
        };
        if subject == ROOT_IRI {
            tree.insert(String::new(), node);
            continue;
        }
        let path_quad = quads.iter().find(|quad| {
            term_iri(&quad.subject).as_deref() == Some(subject.as_str())
                && quad.predicate.to_string() == PATH
        });
        let path = path_quad
            .and_then(|quad| term_literal(&quad.object))
            .ok_or_else(|| TalkError::Data(format!("data node {subject} has no path")))?;
        let parsed = parse_path(&path).map_err(TalkError::Data)?;
        tree.insert(parsed.path, node);
    }
    Ok((tree, meta))
}

/// Build the RDF quads for one data node.
pub fn node_quads(path: &str, node: &TreeNode) -> Result<Vec<Quad>, TalkError> {
    if !path.is_empty() {
        parse_path(path).map_err(TalkError::Data)?;
    }
    let graph = DATA_GRAPH;
    let subject = node_iri(path);
    let kind = if node.is_directory() {
        "directory"
    } else {
        "value"
    };
    let name = path.rsplit('.').next().unwrap_or("");
    let mut quads = vec![
        make_quad(&subject, RDF_TYPE, Term::Iri(iri(DATA_NODE_TYPE)?), graph)?,
        make_quad(&subject, KIND, Term::string(kind), graph)?,
        make_quad(&subject, NAME, Term::string(name), graph)?,
        make_quad(
            &subject,
            PARENT,
            Term::Iri(iri(&node_iri(parent_path(path)))?),
            graph,
        )?,
        make_quad(&subject, PATH, Term::string(path), graph)?,
        make_quad(
            &subject,
            UPDATED_REVISION,
            Term::string(node.revision.to_string()),
            graph,
        )?,
    ];
    if let Some(value) = &node.value {
        quads.push(make_quad(&subject, VALUE, Term::string(value), graph)?);
    }
    if node.is_value() {
        quads.push(make_quad(
            &subject,
            DATATYPE,
            Term::string(if node.datatype.is_empty() {
                "xsd:string"
            } else {
                node.datatype.as_str()
            }),
            graph,
        )?);
    }
    if let Some(description) = &node.description {
        quads.push(make_quad(
            &subject,
            DESCRIPTION,
            Term::string(description),
            graph,
        )?);
    }
    if let Some(order) = node.order {
        quads.push(make_quad(
            &subject,
            ORDER,
            Term::string(order.to_string()),
            graph,
        )?);
    }
    if node.protected {
        quads.push(make_quad(&subject, PROTECTED, Term::string("true"), graph)?);
    }
    Ok(quads)
}

/// Build the metadata quads for the data graph.
pub fn metadata_quads(meta: &DataMeta) -> Result<Vec<Quad>, TalkError> {
    let graph = DATA_GRAPH;
    let mut quads = vec![
        make_quad(
            META_IRI,
            RDF_TYPE,
            Term::Iri(iri(DATA_META_TYPE)?),
            graph,
        )?,
        make_quad(
            META_IRI,
            DATA_REVISION,
            Term::string(meta.revision.to_string()),
            graph,
        )?,
    ];
    if let Some(schema) = &meta.schema_version {
        quads.push(make_quad(
            META_IRI,
            SCHEMA_VERSION,
            Term::string(schema),
            graph,
        )?);
    }
    if let Some(bootstrap) = &meta.bootstrap_version {
        quads.push(make_quad(
            META_IRI,
            BOOTSTRAP_VERSION,
            Term::string(bootstrap),
            graph,
        )?);
    }
    Ok(quads)
}

/// Compare two trees/metadata and return the deletes and inserts for one
/// atomic commit. Legacy `/user/name.txt` storage stays in sync with `user.name`.
pub fn plan_quads(
    rdf: &RdfStore,
    old_tree: &DataTree,
    new_tree: &DataTree,
    old_meta: &DataMeta,
    new_meta: &DataMeta,
) -> Result<(Vec<Quad>, Vec<Quad>), TalkError> {
    let mut deletes = Vec::new();
    let mut inserts = Vec::new();
    let paths: BTreeSet<String> = old_tree
        .nodes()
        .keys()
        .chain(new_tree.nodes().keys())
        .cloned()
        .collect();
    for path in paths {
        match (old_tree.get(&path), new_tree.get(&path)) {
            (Some(old), Some(new)) if old != new => {
                deletes.extend(node_quads(&path, old)?);
                inserts.extend(node_quads(&path, new)?);
            }
            (Some(old), None) => deletes.extend(node_quads(&path, old)?),
            (None, Some(new)) => inserts.extend(node_quads(&path, new)?),
            _ => {}
        }
    }
    if old_meta != new_meta {
        deletes.extend(metadata_quads(old_meta)?);
        inserts.extend(metadata_quads(new_meta)?);
    }

    let old_name = old_tree.value("user.name");
    let new_name = new_tree.value("user.name");
    if old_name != new_name {
        deletes.extend(rdf.legacy_user_name_quads()?);
        if let Some(name) = new_name {
            inserts.push(rdf.legacy_user_name_quad(name)?);
        }
    }
    Ok((deletes, inserts))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_iris_and_parents_are_deterministic() {
        assert_eq!(node_iri(""), ROOT_IRI);
        assert_eq!(node_iri("user.name"), "urn:talk:data:user/name");
        assert_eq!(parent_path("user.name"), "user");
        assert_eq!(parent_path("user"), "");
    }

    #[test]
    fn node_quads_round_trip_through_parse_graph() {
        let mut tree = DataTree::new();
        tree.seed_roots(1).unwrap();
        tree.apply_set("conversation.topic", "RDF", 2).unwrap();
        let meta = DataMeta {
            revision: 2,
            schema_version: Some("1".into()),
            bootstrap_version: Some("1".into()),
        };
        let mut quads = Vec::new();
        for (path, node) in tree.nodes() {
            quads.extend(node_quads(path, node).unwrap());
        }
        quads.extend(metadata_quads(&meta).unwrap());
        let (parsed, parsed_meta) = parse_graph(&quads).unwrap();
        assert_eq!(parsed, tree);
        assert_eq!(parsed_meta, meta);
    }
}
