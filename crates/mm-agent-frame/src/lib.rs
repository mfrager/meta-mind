//! `mm-agent-frame` — Phase 12 AgentFrame (§4 P12).
//!
//! Reusable multi-agent *patterns* coordinated by explicit text messages, a
//! selective revision service, a trustworthy publish path, capability-aware
//! scaffolding, and the joint evaluation apparatus.
//!
//! ```text
//! query ─▶ organizer ─▶ KnowledgePool ─▶ review | voting | planning
//!                │               │
//!          pool hit?        critique → solver (bounded)
//!                           selector judges (evidence-cited)
//!                │
//!                ▼
//!         RevisionManager{φ_t} ─▶ PRESERVED|REVISED|RE-RUN ─▶ ledger
//!                │
//!                ▼
//!         publish (domain checks + provenance + review) ─▶ immutable version
//! ```
//!
//! Text-and-artifact only: messages carry text payloads, never resident
//! internals. `scripts/check-no-latent.sh` fails CI on cache-transport
//! symbols here and in any shared crate (see the script for the list).

#![forbid(unsafe_code)]

pub mod autonomy;
pub mod config;
pub mod eval;
pub mod obligations;
pub mod organizer;
pub mod patterns;
pub mod publish;
pub mod rdf;
pub mod revision;
pub mod runtime;
pub mod telemetry;
pub mod verify;

pub use autonomy::{
    apply_profile, select_guidance, AutonomyProfile, Guidance, ModelMetrics, Scaffolding,
};
pub use config::AgentConfig;
pub use eval::{run_arm, score_task, Ablation, Arm, ArmMetrics};
pub use obligations::{obligations, Obligation};
pub use organizer::{normalize_signature, organize, Composition, KnowledgePool, PoolEntry};
pub use patterns::{
    justification_cites_evidence, run_planning, run_review, run_voting, Candidate, Critique,
    PatternMessage, PlanningRun, ReviewRun, VotingRun,
};
pub use publish::{
    required_checks, DomainCheck, Family, PublishCandidate, PublishError, PublishedVersion,
    Registry, ValidationReport,
};
pub use rdf::{
    publication_iri, publish_quads, q12_lineage, q14_retention, q16_releases, q9_rollup,
    s19_violations, s20_violations, s21_violations, s22_violations, usage_quad, validation_iri,
    version_iri, withdrawal_quads, AdmissionLineage,
};
pub use revision::{
    Acceptance, Disposition, ImplicatedNode, LedgerRow, RevisionError, RevisionLedger,
    RevisionManager,
};
pub use runtime::{lock_environment, restore_matches, EnvironmentLock, RuntimePin};
pub use telemetry::{AgentEvent, Telemetry};
pub use verify::{verify_end_state, verify_selection, PatternVerification};
