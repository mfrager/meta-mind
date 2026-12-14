//! `mm-primitive-runtime` — Phase 5 COMPOSE service (§4 P5).
//!
//! The composition mechanism as a service the model may use, never a
//! mandatory pipeline (O12): a task-local [`TaskGraph`](mm_primitive_core::TaskGraph)
//! with localized requests, dependency edges that carry results and
//! messages, round-scoped execution, and evidence-driven replanning —
//! while direct shell work and single-primitive calls stay fully
//! supported. Plan §2.2: `mm-primitive-runtime::{GraphStore, Scheduler,
//! RevisionManager, ComposeHelper}`, `mm-primitive-messaging::MessageBus`.

#![forbid(unsafe_code)]

pub mod cli;
pub mod compose;
pub mod config;
pub mod demand;
pub mod events;
pub mod graph;
pub mod rdf;
pub mod revision;
pub mod schedule;

pub use cli::{graph_cli, CliOutput};
pub use compose::{ComposeHelper, ComposeProposal};
pub use config::GraphConfig;
pub use demand::{check_demand, DemandAudit, DemandViolation};
pub use events::{
    edge_traffic_data, emit_abandoned_finishes, emit_snapshot, graph_snapshot_data,
    node_finished_data, node_started_data, revision_data, revision_data_with_evidence, EventSink,
    EventStoreSink, NodeFinishedStatus, NullSink, VecSink,
};
pub use graph::{GraphEvent, GraphStore, GraphValidationError, ValidationReport};
pub use revision::{split_revision_notes, RevisionError, RevisionLedger, RevisionManager};
pub use schedule::{
    ArtifactLockSet, NodeContext, NodeExecutor, RoundArgs, RoundOutcome, RunOutcome, ScheduleError,
    Scheduler,
};
