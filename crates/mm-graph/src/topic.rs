//! Current-topic label storage in the conversation graph.
//!
//! The topic label lives on `urn:mm:topic:current` via the `urn:mm:label`
//! predicate. `<None>` is a controller-level sentinel for "no topic" and is
//! never persisted: clearing the label means deleting the label quad.

use std::sync::Arc;

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, QuadPattern, Term};

use crate::names::{self, graphs};

/// Predicate carrying the human-readable topic label.
pub const LABEL_PREDICATE: &str = "urn:mm:label";

fn label_predicate() -> mm_core::Result<Id> {
    Id::new(LABEL_PREDICATE).map_err(|error| mm_core::MmError::Config(error.to_string()))
}

fn topic_subject() -> mm_core::Result<Term> {
    Ok(Term::Iri(Id::new(names::TOPIC_CURRENT).map_err(
        |error| mm_core::MmError::Config(error.to_string()),
    )?))
}

fn conversation_graph() -> mm_core::Result<GraphName> {
    Ok(GraphName::Iri(Id::new(graphs::CONVERSATION).map_err(
        |error| mm_core::MmError::Config(error.to_string()),
    )?))
}

/// Reads the current topic label, if one is stored.
///
/// Returns `Ok(None)` when no label quad exists (the controller renders
/// `<None>` in that case).
pub fn read_label(
    store: &Arc<dyn cubecast::core::rdf::RdfStore>,
) -> mm_core::Result<Option<String>> {
    let pattern = QuadPattern::new()
        .with_subject(topic_subject()?)
        .with_predicate(label_predicate()?)
        .with_graph(conversation_graph()?);
    let quads = store
        .get(pattern)
        .map_err(|error| mm_core::MmError::Graph(error.to_string()))?;
    let mut labels: Vec<String> = quads
        .iter()
        .filter_map(|quad| match &quad.object {
            Term::Literal(literal) => Some(literal.value.clone()),
            _ => None,
        })
        .collect();
    labels.sort();
    labels.dedup();
    Ok(labels.into_iter().next())
}

/// Replaces the current topic label.
///
/// `None` clears the label (delete only). `Some` validates the label is
/// non-blank and never the `<None>` sentinel, then deletes any existing
/// label quads before inserting the new one.
pub fn write_label(
    store: &Arc<dyn cubecast::core::rdf::RdfStore>,
    label: Option<&str>,
) -> mm_core::Result<()> {
    if let Some(text) = label {
        if text.trim().is_empty() {
            return Err(mm_core::MmError::Codec(
                "topic label must not be blank".into(),
            ));
        }
        if text.trim() == names::TOPIC_NONE_SENTINEL {
            return Err(mm_core::MmError::Codec(
                "refusing to persist the <None> sentinel as a topic label".into(),
            ));
        }
    }
    let pattern = QuadPattern::new()
        .with_subject(topic_subject()?)
        .with_predicate(label_predicate()?)
        .with_graph(conversation_graph()?);
    let existing = store
        .get(pattern)
        .map_err(|error| mm_core::MmError::Graph(error.to_string()))?;
    if !existing.is_empty() {
        store
            .delete(&existing)
            .map_err(|error| mm_core::MmError::Graph(error.to_string()))?;
    }
    if let Some(text) = label {
        let quad = Quad {
            subject: topic_subject()?,
            predicate: label_predicate()?,
            object: Term::string(text.trim()),
            graph: conversation_graph()?,
        };
        store
            .insert(std::slice::from_ref(&quad))
            .map_err(|error| mm_core::MmError::Graph(error.to_string()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GraphEngine;

    #[test]
    fn label_starts_absent_and_round_trips() {
        let engine = GraphEngine::in_memory().unwrap();
        assert_eq!(read_label(engine.store()).unwrap(), None);
        write_label(engine.store(), Some("Being Substrate architecture")).unwrap();
        assert_eq!(
            read_label(engine.store()).unwrap().as_deref(),
            Some("Being Substrate architecture")
        );
        // Replace is a single label, never two.
        write_label(engine.store(), Some("Revised topic label here")).unwrap();
        assert_eq!(
            read_label(engine.store()).unwrap().as_deref(),
            Some("Revised topic label here")
        );
        // Clearing returns to absent.
        write_label(engine.store(), None).unwrap();
        assert_eq!(read_label(engine.store()).unwrap(), None);
    }

    #[test]
    fn sentinel_and_blank_labels_are_rejected() {
        let engine = GraphEngine::in_memory().unwrap();
        assert!(write_label(engine.store(), Some("<None>")).is_err());
        assert!(write_label(engine.store(), Some("   ")).is_err());
        assert_eq!(read_label(engine.store()).unwrap(), None);
    }
}
