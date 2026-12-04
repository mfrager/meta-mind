//! Phase 4 VERIFY: independent, evidence-backed, authoritative verification.
//!
//! A verification service whose verdict the model cannot override (O8):
//! any hard `Fail` wins, `Inconclusive` never counts as pass, and model
//! self-assessment is advisory only. Mandatory host checks cannot be
//! bypassed by model instruction (O13). Failures attribute to implicated
//! primitives (direct vs suspected) and produce machine-usable revision
//! guidance for Phase 5 and 12b (O9-inputs).
//!
//! [`VerificationEngine::verify`] is pure and deterministic: collectors run
//! commands through child processes with runtime-grade discipline (timeout,
//! cancellation, output caps, cleared environment) and hand evidence to the
//! engine. Reports are immutable, addressable, diffable, and go stale when
//! artifact hashes move.

pub mod attribution;
pub mod cli;
pub mod collectors;
pub mod engine;
pub mod false_pass;
pub mod guidance;
pub mod policy;
pub mod profiles;
pub mod rdf;
pub mod report;
pub mod store;
pub mod verdict;

pub use attribution::{Certainty, ObservedFailure};
pub use collectors::{CollectedEvidence, EvidenceCollector, ProcessCollector};
pub use engine::{HumanApproval, VerificationEngine, VerifyError, VerifyInput};
pub use false_pass::{
    wilson_interval, ArmMetrics, DefectKind, FalsePassStudy, StudyArm, StudyTask, TaskOutcome,
};
pub use guidance::{build_guidance, GuidanceAction};
pub use policy::{MandatoryPolicy, PolicyGate};
pub use profiles::{required_checks, CheckId, Profile, VerifyConfig};
pub use report::{diff_reports, explain_report, ReportDiff, ReportId, StoredReport};
pub use store::{ArtifactSnapshot, EvidenceStore};
pub use verdict::{combine_verdict, CheckOutcome};
