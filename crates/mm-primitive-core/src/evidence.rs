//! Evidence: the authority verdicts read (O8). Model opinion never
//! overrides a failed build/test/compile/schema check.

use ulid::Ulid;

/// Evidence id.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct EvidenceId(pub Ulid);

impl EvidenceId {
    /// Fresh id.
    #[must_use]
    pub fn new() -> Self {
        Self(Ulid::from_datetime(std::time::SystemTime::now()))
    }

    /// Nil id.
    #[must_use]
    pub fn nil() -> Self {
        Self(Ulid::nil())
    }
}

impl Default for EvidenceId {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the evidence came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceSource {
    /// Compiler.
    Compiler,
    /// Test runner.
    TestRunner,
    /// Runtime execution.
    Runtime,
    /// External service.
    ExternalService,
    /// Schema validator.
    SchemaValidator,
    /// Model self-assessment (advisory only).
    ModelAssessment,
    /// Human approval.
    HumanApproval,
    /// Diff/scope check.
    Diff,
}

/// Evidence outcome. `Inconclusive` never counts as pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceResult {
    /// Check passed.
    Pass,
    /// Check failed (authoritative).
    Fail,
    /// Advisory only.
    Warning,
    /// Not enough to decide.
    Inconclusive,
}

/// What was checked.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EvidenceSubject {
    /// Artifact/component/citation under test.
    pub subject: String,
    /// Kind (`artifact`, `component`, `need`, `citation`, ...).
    #[serde(default = "default_subject_kind")]
    pub kind: String,
}

fn default_subject_kind() -> String {
    "artifact".into()
}

/// One evidence record.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Evidence {
    /// Evidence id.
    pub id: EvidenceId,
    /// Task id.
    pub task_id: crate::ids::TaskId,
    /// Round.
    pub round: u32,
    /// Source.
    pub source: EvidenceSource,
    /// Outcome.
    pub result: EvidenceResult,
    /// Subject.
    pub subject: EvidenceSubject,
    /// Command that produced it, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Exit code, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

/// Verdict over a round. Any hard `Fail` ⇒ `Fail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// All required checks passed.
    Pass,
    /// A required check failed.
    Fail,
    /// Missing evidence or only soft results.
    Inconclusive,
}

/// One implicated primitive from verification.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImplicatedPrimitive {
    /// Primitive id.
    pub id: crate::ids::PrimitiveId,
    /// Direct (named by the error) or suspected (ranked candidate).
    pub certainty: String,
    /// Why it is implicated.
    pub rationale: String,
}

/// Machine-usable revision guidance consumed by the scheduler.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RevisionGuidance {
    /// Action (`Replan`, `Rebind`, `Reactivate`, `ActivateNew`,
    /// `RequestClarification`, `Escalate`).
    pub action: String,
    /// Targets.
    #[serde(default)]
    pub targets: Vec<String>,
    /// Rationale.
    pub rationale: String,
}

/// Verification report for one round.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VerificationReport {
    /// Verdict.
    pub verdict: Verdict,
    /// Observed failures.
    #[serde(default)]
    pub failures: Vec<String>,
    /// Implicated primitives.
    #[serde(default)]
    pub implicated: Vec<ImplicatedPrimitive>,
    /// Guidance for the scheduler.
    #[serde(default)]
    pub guidance: Vec<RevisionGuidance>,
    /// Evidence backing the verdict.
    #[serde(default)]
    pub evidence: Vec<EvidenceId>,
}
