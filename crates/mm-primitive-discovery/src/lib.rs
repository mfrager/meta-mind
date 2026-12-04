//! `mm-primitive-discovery` — Phase 2 discovery (§4 P2 design 4).
//!
//! Two modes, both recorded: (a) similarity retrieval over descriptors
//! (FTS) returning top-`m` with scores; (b) whole-library assessment which
//! escapes the Prop. 3.3 ceiling. Discovery returns compact records;
//! `inspect` returns the full interface; `load` materializes the resource.
//! Assessment is a proposal, never an activation (O7).

#![forbid(unsafe_code)]

pub mod assess;
pub mod index;
pub mod metrics;
pub mod service;

pub use assess::{Assessor, BatchAssessor, DeterministicPrefilter, FixtureAssessor};
pub use index::{InMemoryIndex, RetrievalIndex, ScoredHit};
pub use metrics::{hit_at_m, recall_at_m, QueryMetrics};
pub use service::{DiscoveryMode, DiscoveryService};
