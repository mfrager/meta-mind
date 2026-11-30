//! Scoped quad access over the cubecast store.
//!
//! Internal callers (context providers, the `graph` tool in Phase 5) go
//! through [`GraphEngine`]. The LLM never receives raw SPARQL: SPARQL here is
//! an internal capability gated by graph-ownership checks in later phases.

use std::sync::Arc;

use cubecast::core::model::{GraphName, Quad, QuadPattern, QueryResult};
use cubecast::core::rdf::RdfStore;

use crate::names::{is_known_graph, BEING_SELF};

/// Scoped access errors: unknown graphs are rejected before touching storage.
#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    /// The requested graph is not one of the known `urn:mm:graph:*` graphs.
    #[error("unknown graph: {0}")]
    UnknownGraph(String),
    /// The underlying cubecast store failed.
    #[error("store error: {0}")]
    Store(String),
}

impl From<GraphError> for mm_core::MmError {
    fn from(error: GraphError) -> Self {
        match error {
            GraphError::UnknownGraph(name) => {
                mm_core::MmError::Graph(format!("unknown graph: {name}"))
            }
            GraphError::Store(message) => mm_core::MmError::Graph(message),
        }
    }
}

fn store_error(error: cubecast::core::error::Error) -> GraphError {
    GraphError::Store(error.to_string())
}

/// Parses `urn:mm:graph:*` into a [`GraphName`], rejecting anything else.
pub fn parse_graph(iri: &str) -> Result<GraphName, GraphError> {
    if !is_known_graph(iri) {
        return Err(GraphError::UnknownGraph(iri.to_owned()));
    }
    let id = cubecast::core::id::Id::new(iri)
        .map_err(|error| GraphError::UnknownGraph(format!("{iri}: {error}")))?;
    Ok(GraphName::Iri(id))
}

/// Thin wrapper around the cubecast store handle.
///
/// The engine is opened once per server process (`Cubecast`/`GraphBackend`
/// equivalent) and shared as `Arc<GraphEngine>` in `mm-serve::AppState`.
pub struct ScopedStore {
    inner: Arc<dyn RdfStore>,
}

impl ScopedStore {
    /// Wraps an already-opened cubecast store.
    #[must_use]
    pub fn new(store: Arc<dyn RdfStore>) -> Self {
        Self { inner: store }
    }

    /// Returns the underlying store handle (for the engine owner only).
    #[must_use]
    pub fn inner(&self) -> &Arc<dyn RdfStore> {
        &self.inner
    }

    /// Reads every quad in one known graph.
    ///
    /// # Errors
    ///
    /// Returns [`GraphError::UnknownGraph`] before touching storage, or
    /// [`GraphError::Store`] when the backend fails.
    pub fn read_graph(&self, graph: &str) -> Result<Vec<Quad>, GraphError> {
        let name = parse_graph(graph)?;
        self.inner
            .get(QuadPattern::new().with_graph(name))
            .map_err(store_error)
    }

    /// Applies an idempotent insert batch into one known graph.
    ///
    /// # Errors
    ///
    /// Returns [`GraphError::UnknownGraph`] or [`GraphError::Store`].
    pub fn insert_into(&self, graph: &str, quads: &[Quad]) -> Result<(), GraphError> {
        let name = parse_graph(graph)?;
        let expected = name.to_string();
        for quad in quads {
            if quad.graph.to_string() != expected {
                return Err(GraphError::Store(format!(
                    "quad graph {} does not match target {expected}",
                    quad.graph
                )));
            }
        }
        self.inner.insert(quads).map_err(store_error)
    }

    /// Evaluates an internal SPARQL query (never LLM-supplied in Phase 1).
    ///
    /// # Errors
    ///
    /// Returns [`GraphError::Store`] when the engine rejects the query.
    pub fn sparql_query(&self, sparql: &str) -> Result<QueryResult, GraphError> {
        self.inner.query(sparql).map_err(store_error)
    }

    /// Returns whether the Being seed is present (bootstrapped store check).
    pub fn is_seeded(&self) -> bool {
        let Ok(being) = cubecast::core::id::Id::new(BEING_SELF) else {
            return false;
        };
        let pattern = QuadPattern::new().with_subject(cubecast::core::model::Term::Iri(being));
        self.inner
            .get(pattern)
            .map(|quads| !quads.is_empty())
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_graphs_are_rejected_before_storage() {
        assert!(parse_graph("urn:mm:graph:bogus").is_err());
        assert!(parse_graph("default").is_err());
        assert!(parse_graph(crate::names::graphs::MEMORY).is_ok());
    }
}
