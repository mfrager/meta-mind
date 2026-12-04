//! `mm-primitive-registry` — Phase 2 catalog (§2.2 P2, §13.18 P2).
//!
//! Exact id/version lookup, filtered search, dependency cycle detection,
//! version pinning, tombstones, content-addressed resources, bounded CLI,
//! fixture primitives, and the cubecast graph projection (catalog records).

#![forbid(unsafe_code)]

pub mod artifact;
pub mod cli;
pub mod fixtures;
pub mod migrate;
pub mod rdf;
pub mod registry;

pub use artifact::{ArtifactStore, InstrumentedStore};
pub use cli::{run_cli, CliOutput};
pub use fixtures::{echo_fixture, failing_fixture, grounding_fixture};
pub use registry::{PrimitiveRegistry, RegistryError, SearchFilter};
