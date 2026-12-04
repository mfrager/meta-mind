//! `mm-dev-frame` — Phase 6 DevFrame (§4 P6).
//!
//! Each repository component becomes a primitive that owns its artifact,
//! edits only itself, and routes interface-change requirements to the
//! components that must follow — with repository-level verification and
//! diagnosis. Inactive components receive zero model calls (O6);
//! collaboration is verbatim directed messages applied in the same round
//! (O5); revision is selective with preserved-work accounting (O9).

#![forbid(unsafe_code)]

pub mod collaborator;
pub mod config;
pub mod diagnosis;
pub mod editor;
pub mod executor;
pub mod harness;
pub mod index;
pub mod library;
pub mod planner;
pub mod rdf;
pub mod snapshot;
pub mod telemetry;

pub use collaborator::{parse_message, render_message, wrap_message, DevMessage, DevMessageKind};
pub use config::DevConfig;
pub use diagnosis::{DevDiagnosis, Diagnoser};
pub use editor::{ComponentEditor, DevModel, EditProposal, EditorError, LocalContext};
pub use executor::DevNodeExecutor;
pub use harness::{CommandEvidence, ExecutionHarness, HarnessError, HoldoutSet, TaskResult};
pub use index::{Component, RepositoryIndex};
pub use library::{InducedLibrary, InducedRecord};
pub use planner::{ActivationPlan, ActivationPlanner, PlannedComponent};
pub use snapshot::{PreservedWork, Snapshot};
pub use telemetry::{DevEvent, Telemetry};
