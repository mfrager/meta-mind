//! `mm-math-frame` — Phase 10 MathFrame (§4 P10).
//!
//! Proof methods compete by committing to how they would prove *this* goal;
//! ranking is deterministic and auditable; Lean alone decides success.
//!
//! ```text
//! library ─▶ domain pre-filter ─▶ batched self-advertisement (whole library)
//!                                        │
//!                                        ▼
//!                              commitment gate ─▶ tiered rank ─▶ runoff (top-10)
//!                                        │
//!                                        ▼
//!                              top contract ─▶ Lean loop (≤10) ─▶ repair
//!                                        │
//!                                     cheat scan (sorry/admit/axiom/...)
//!                                        │
//!                                        ▼
//!                              Fail | Proved (kernel artifact only)
//! ```
//!
//! The selector never sees Lean source; the prover never sees ranking
//! rationale (§4 P10 design 2). Lean runs as an external process tool with a
//! host-enforced timeout — never as a language backend (§14.17 P10).

#![forbid(unsafe_code)]

pub mod advertise;
pub mod cheat;
pub mod config;
pub mod contract;
pub mod coordinator;
pub mod filter;
pub mod gate;
pub mod lean;
pub mod library;
pub mod rdf;
pub mod repair;
pub mod telemetry;
pub mod verify;

pub use advertise::{Assessor, DeterministicAssessor, Goal, MethodProposal, Role};
pub use cheat::{scan as cheat_scan, CheatKind};
pub use config::MathConfig;
pub use contract::{
    FormalCondition, FormalObligation, FormalStatement, LeanArtifactRef, MethodContract,
    ProofAction, SelectionView, VerifiedMaterial,
};
pub use coordinator::{MathCoordinator, ProveReport};
pub use filter::domain_prefilter;
pub use gate::{apply_gate, gate, rank, runoff, GateReason};
pub use lean::{
    parse_diagnostics, LeanDiagnostic, LeanError, LeanResult, LeanRunner, ProcessLeanRunner,
    StubLeanRunner,
};
pub use library::{admit, admit_with_stub, AdmissionError, AdmissionRecord, Library, LibraryEntry};
pub use rdf::{
    admission_quads, artifact_iri, contract_quads, publication_iri, q12_lineage, q3_closure,
    s19_violations, s5_violations, task_graph, validation_iri, version_iri, AdmissionLineage,
    LeanArtifactQuad, VersionNode,
};
pub use repair::{prove_with_repair, ProofAttempt};
pub use telemetry::{MathEvent, Telemetry};
pub use verify::{verify_math, MathVerification};
