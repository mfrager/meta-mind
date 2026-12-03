//! `mm-graph` — the Metamind RDF graph backend on the cubecast engine.
//!
//! One server process opens one [`GraphEngine`] (one RocksDB directory or one
//! in-memory store), seeds the Being/user/conversation identity graphs, and
//! shares it as `Arc<GraphEngine>` in `mm-serve::AppState`. The LLM never sees
//! raw SPARQL; SPARQL is an internal capability used by context providers and
//! the future `graph` tool under permission checks.
#![forbid(unsafe_code)]

pub mod export;
pub mod names;
pub mod rdf_xml;
pub mod seed;
pub mod store;
pub mod topic;

use std::path::PathBuf;
use std::sync::Arc;

use cubecast::core::config::{StorageBackend, StorageConfig};
use cubecast::core::model::{Quad, QueryResult};

pub use seed::{seed_quads, BeingSeed};
pub use store::{parse_graph, GraphError, ScopedStore};

/// Open RDF engine: a cubecast multi-graph backend plus a scoped accessor.
///
/// The backend field keeps the store alive; all operations delegate to the
/// shared `Arc<dyn RdfStore>` handle so `GraphEngine` is cheap to clone via
/// `Arc`.
pub struct GraphEngine {
    backend: cubecast::graph::GraphBackend,
    scoped: ScopedStore,
    /// Database directory for persistent stores, or `<memory>` for tests.
    pub location: PathBuf,
    revision: std::sync::atomic::AtomicU64,
}

impl std::fmt::Debug for GraphEngine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GraphEngine")
            .field("location", &self.location)
            .finish_non_exhaustive()
    }
}

impl GraphEngine {
    /// Opens a fresh in-memory engine (tests and environments without RocksDB).
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError::Graph`] when the engine cannot initialise.
    pub fn in_memory() -> mm_core::Result<Self> {
        let storage = StorageConfig::default();
        Self::from_storage(storage, PathBuf::from("<memory>"))
    }

    /// Opens (creating if necessary) a persistent store at `path`.
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError::Graph`] when the directory cannot be opened.
    pub fn open(path: impl Into<PathBuf>) -> mm_core::Result<Self> {
        let path = path.into();
        let storage = StorageConfig {
            backend: StorageBackend::Persistent,
            path: Some(path.clone()),
            ..StorageConfig::default()
        };
        Self::from_storage(storage, path)
    }

    /// Opens the engine described by the Metamind server config.
    ///
    /// `graph.in_memory = true` forces an in-memory store (route tests);
    /// otherwise `<data_dir>/graph` (or the explicit `[graph] path`) is used.
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError`] when storage fails or the seed is invalid.
    pub fn from_mm_config(
        cfg: &mm_core::Config,
        being_name: &str,
        user_name: &str,
        user_role: &str,
    ) -> mm_core::Result<Self> {
        let engine = if cfg.graph.in_memory {
            Self::in_memory()?
        } else {
            let dir = cfg.graph.storage_path(&cfg.data_dir);
            Self::open(dir)?
        };
        let seed = BeingSeed::new(being_name, user_name, user_role)?;
        engine.seed(&seed)?;
        Ok(engine)
    }

    fn from_storage(storage: StorageConfig, location: PathBuf) -> mm_core::Result<Self> {
        let is_memory = location.as_os_str() == "<memory>";
        if !is_memory {
            if let Some(parent) = location.parent() {
                std::fs::create_dir_all(parent).map_err(mm_core::MmError::from)?;
            }
        }
        let backend = cubecast::graph::GraphBackend::single(&storage)
            .map_err(|error| mm_core::MmError::Graph(error.to_string()))?;
        let store = backend.rdf_store();
        Ok(Self {
            backend,
            scoped: ScopedStore::new(store),
            location,
            revision: std::sync::atomic::AtomicU64::new(0),
        })
    }

    /// Returns the underlying cubecast store handle.
    #[must_use]
    pub fn store(&self) -> &Arc<dyn cubecast::core::rdf::RdfStore> {
        self.scoped.inner()
    }

    /// Returns the cubecast multi-graph backend (kept alive by the engine).
    #[must_use]
    pub fn backend(&self) -> &cubecast::graph::GraphBackend {
        &self.backend
    }

    /// Idempotent seed: inserts identity/user/conversation quads.
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError`] when seed construction or insert fails.
    pub fn seed(&self, seed: &BeingSeed) -> mm_core::Result<()> {
        let quads = seed_quads(seed)?;
        self.scoped
            .insert_into(crate::names::graphs::IDENTITY, &quads[0..2])
            .map_err(mm_core::MmError::from)?;
        self.scoped
            .insert_into(crate::names::graphs::USER, &quads[2..4])
            .map_err(mm_core::MmError::from)?;
        self.scoped
            .insert_into(crate::names::graphs::CONVERSATION, &quads[4..7])
            .map_err(mm_core::MmError::from)?;
        self.bump_revision();
        Ok(())
    }

    /// Current graph write revision (monotonic per process).
    #[must_use]
    pub fn graph_revision(&self) -> u64 {
        self.revision.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Bumps the revision after a write (seed, topic write, tool write).
    pub fn bump_revision(&self) -> u64 {
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .saturating_add(1)
    }

    /// Scoped insert that bumps the revision (inspector push source).
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError`] for unknown graphs or backend failures.
    pub fn insert_into(
        &self,
        graph: &str,
        quads: &[cubecast::core::model::Quad],
    ) -> mm_core::Result<()> {
        self.scoped
            .insert_into(graph, quads)
            .map_err(mm_core::MmError::from)?;
        self.bump_revision();
        Ok(())
    }

    /// Reads every quad in one known graph.
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError`] for unknown graphs or backend failures.
    pub fn read_graph(&self, graph: &str) -> mm_core::Result<Vec<Quad>> {
        self.scoped
            .read_graph(graph)
            .map_err(mm_core::MmError::from)
    }

    /// Evaluates an internal SPARQL query.
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError`] when the engine rejects the query.
    pub fn sparql_query(&self, sparql: &str) -> mm_core::Result<QueryResult> {
        self.scoped
            .sparql_query(sparql)
            .map_err(mm_core::MmError::from)
    }

    /// Returns whether the Being seed is present.
    #[must_use]
    pub fn is_seeded(&self) -> bool {
        self.scoped.is_seeded()
    }

    /// Reads the current topic label, if one is stored (`None` renders as
    /// `<None>` at the controller layer and is never persisted).
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError`] when the backend fails.
    pub fn topic_label(&self) -> mm_core::Result<Option<String>> {
        crate::topic::read_label(self.store())
    }

    /// Replaces (`Some`) or clears (`None`) the current topic label.
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError`] when the label is blank, is the `<None>`
    /// sentinel, or the backend fails.
    pub fn set_topic_label(&self, label: Option<&str>) -> mm_core::Result<()> {
        crate::topic::write_label(self.store(), label)?;
        self.bump_revision();
        Ok(())
    }

    /// Serializes one operation-scoped RDF/XML fragment (Phase 1 subset).
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError::Codec`] when inputs are blank or the
    /// fragment exceeds `max_fragment_bytes`.
    pub fn fragment_xml(
        &self,
        input: &rdf_xml::FragmentInput,
        max_fragment_bytes: usize,
    ) -> mm_core::Result<String> {
        rdf_xml::to_rdf_xml(input, max_fragment_bytes)
    }

    /// Storage location label (path or `<memory>`), for `/api/health` and logs.
    #[must_use]
    pub fn location_label(&self) -> String {
        self.location.display().to_string()
    }
}

/// Test helper: opens a tempdir-backed persistent engine.
#[cfg(test)]
pub fn open_test_persistent(dir: &std::path::Path) -> mm_core::Result<GraphEngine> {
    GraphEngine::open(dir.join("graph"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_seed_roundtrip() {
        let engine = GraphEngine::in_memory().unwrap();
        assert!(!engine.is_seeded());
        let seed = BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        assert!(engine.is_seeded());
        // Idempotent: seeding twice keeps the same quad count in each graph.
        let before = engine
            .read_graph(crate::names::graphs::IDENTITY)
            .unwrap()
            .len();
        engine.seed(&seed).unwrap();
        let after = engine
            .read_graph(crate::names::graphs::IDENTITY)
            .unwrap()
            .len();
        assert_eq!(before, after);
    }

    #[test]
    fn unknown_graph_is_rejected() {
        let engine = GraphEngine::in_memory().unwrap();
        assert!(engine.read_graph("urn:mm:graph:bogus").is_err());
    }

    #[test]
    fn seeded_identity_is_queryable() {
        let engine = GraphEngine::in_memory().unwrap();
        let seed = BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let quads = engine.read_graph(crate::names::graphs::IDENTITY).unwrap();
        assert_eq!(quads.len(), 2);
    }

    #[test]
    fn revision_is_monotonic_across_seed_topic_and_write() {
        use cubecast::core::id::Id;
        use cubecast::core::model::{GraphName, Quad, Term};
        let engine = GraphEngine::in_memory().unwrap();
        let start = engine.graph_revision();
        let seed = BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        let after_seed = engine.graph_revision();
        assert!(after_seed > start, "seed bumps the revision");
        engine.set_topic_label(Some("phase 3")).unwrap();
        let after_topic = engine.graph_revision();
        assert!(after_topic > after_seed, "topic write bumps the revision");
        engine
            .insert_into(
                crate::names::graphs::MEMORY,
                &[Quad {
                    subject: Term::Iri(Id::new("urn:mm:memory:phase3").unwrap()),
                    predicate: Id::new("urn:mm:label").unwrap(),
                    object: Term::string("phase 3"),
                    graph: GraphName::Iri(Id::new(crate::names::graphs::MEMORY).unwrap()),
                }],
            )
            .unwrap();
        assert!(
            engine.graph_revision() > after_topic,
            "tool write bumps the revision"
        );
    }

    #[test]
    fn persistent_engine_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let engine = open_test_persistent(dir.path()).unwrap();
        let seed = BeingSeed::new("Test Being", "Test User", "primary-user").unwrap();
        engine.seed(&seed).unwrap();
        assert!(engine.is_seeded());
        assert!(engine.location_label().contains("graph"));
    }
}
