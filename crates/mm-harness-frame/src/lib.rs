//! `mm-harness-frame` — Phase 11 HarnessFrame (§4 P11).
//!
//! Task harnesses are compiled from implemented, tested, scope-declared
//! control operations — never generated control code per task — with a
//! deterministic compiler, structural validation, and seed fallback.
//!
//! ```text
//! catalog scopes ─▶ composer π ─▶ intent | keep-seed
//!                                       │
//!                                       ▼
//!                              compiler K ─▶ diagnostics (bounded correction)
//!                                       │
//!                                       ▼
//!                          CompiledPlan ─▶ host-side guards ─▶ actor run
//!                                       │
//!                          invalid ─▶ seed fallback (recorded)
//! ```
//!
//! The composer reads scopes, never implementations. The compiler is
//! deterministic; the coordinator enforces guards host-side so the actor
//! cannot disable them. Harness ops execute through the shell — never as a
//! new backend (§14.17 P11).

#![forbid(unsafe_code)]

pub mod admission;
pub mod compiler;
pub mod composer;
pub mod config;
pub mod guard;
pub mod mining;
pub mod op;
pub mod plan;
pub mod rdf;
pub mod runtime;
pub mod telemetry;
pub mod verify;

pub use admission::{admit, AdmissionError, AdmissionRecord, Candidate};
pub use compiler::{
    check_flow, compile, validate_structure, AvailableContext, CompileError, Diagnostic,
};
pub use composer::{compose_scopes, correct_bounded, ComposerOutput, CompositionIntent, ScopeView};
pub use config::HarnessConfig;
pub use guard::localize_first_failure;
pub use guard::{replay_checks, GuardReport, HostEnforcer, Snapshot};
pub use mining::{
    cluster_deficiencies, matched_delta, DeficiencyCluster, FailedTrajectory, MatchedRun,
};
pub use op::{check_replay_op, first_failure_localizer_op, seed_library, state_guard_op};
pub use op::{HarnessOp, OpContract, OpKind, Scope};
pub use plan::{CompiledPlan, EdgeCondition, HarnessEdge, HarnessGraph, HarnessNode};
pub use rdf::{
    admission_quads, fallback_iri, fallback_quads, op_quads, op_version_iri, plan_iri, plan_quads,
    publication_iri, q12_lineage, q3_closure, s19_violations, s6_violations, task_graph,
    validation_iri, AdmissionLineage,
};
pub use runtime::{HarnessRun, OpExecution};
pub use telemetry::{HarnessEvent, Telemetry};
pub use verify::{verify_harness, HarnessVerification};
