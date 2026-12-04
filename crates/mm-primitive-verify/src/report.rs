//! Report lifecycle: immutable, addressable, diffable, stale-aware.
//!
//! A report is written once. A re-check creates a *new* report referencing
//! the previous one and the evidence it supersedes. A report whose pinned
//! artifact hashes no longer match is marked stale and cannot justify a
//! pass; the scheduler re-runs required checks before accepting it.

use std::collections::HashMap;

use mm_primitive_core::{TaskId, Verdict, VerificationReport};
use ulid::Ulid;

use crate::attribution::ObservedFailure;
use crate::profiles::Profile;

/// Report id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ReportId(pub String);

impl ReportId {
    /// Fresh id.
    #[must_use]
    pub fn new() -> Self {
        Self(
            Ulid::from_datetime(std::time::SystemTime::now())
                .to_string()
                .to_ascii_lowercase(),
        )
    }
}

impl Default for ReportId {
    fn default() -> Self {
        Self::new()
    }
}

/// Verdict name for telemetry and prompts.
#[must_use]
pub fn verdict_name(verdict: Verdict) -> String {
    match verdict {
        Verdict::Pass => "pass".into(),
        Verdict::Fail => "fail".into(),
        Verdict::Inconclusive => "inconclusive".into(),
    }
}

/// Stored verification report: core verdict + P4 metadata.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredReport {
    /// Addressable id (`verify explain <id>`).
    pub id: ReportId,
    /// Task scope.
    pub task: TaskId,
    /// Round verified.
    pub round: u32,
    /// Profile checked.
    pub profile: Profile,
    /// Core verdict record (Phase 5 reads this shape).
    pub core: VerificationReport,
    /// Observed failures with attribution.
    #[serde(default)]
    pub observed: Vec<ObservedFailure>,
    /// Pinned artifact hashes at verification time.
    #[serde(default)]
    pub artifact_hashes: HashMap<String, String>,
    /// Previous report this one supersedes, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<ReportId>,
    /// True once hashes move (stale reports cannot justify a pass).
    #[serde(default)]
    pub stale: bool,
}

impl StoredReport {
    /// Profile name for telemetry.
    #[must_use]
    pub fn profile_name(&self) -> String {
        self.profile.name().into()
    }

    /// Artifact subjects cited (evidence + pins); all must exist (NC13).
    #[must_use]
    pub fn artifact_subjects(&self) -> Vec<&String> {
        let mut subjects: Vec<&String> = self.artifact_hashes.keys().collect();
        subjects.sort();
        subjects.dedup();
        subjects
    }
}

/// Verdict + failure diff between two reports of one task.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReportDiff {
    /// Old verdict → new verdict when changed.
    pub verdict_changed: Option<(String, String)>,
    /// Failure criteria added.
    pub failures_added: Vec<String>,
    /// Failure criteria removed.
    pub failures_removed: Vec<String>,
    /// True when the new report supersedes the old.
    pub supersedes: bool,
}

/// Diff two reports (same task).
#[must_use]
pub fn diff_reports(old: &StoredReport, new: &StoredReport) -> ReportDiff {
    let verdict_changed = if old.core.verdict == new.core.verdict {
        None
    } else {
        Some((
            verdict_name(old.core.verdict),
            verdict_name(new.core.verdict),
        ))
    };
    let old_failures: std::collections::HashSet<&str> = old
        .observed
        .iter()
        .map(|failure| failure.criterion.as_str())
        .collect();
    let new_failures: std::collections::HashSet<&str> = new
        .observed
        .iter()
        .map(|failure| failure.criterion.as_str())
        .collect();
    let mut failures_added: Vec<String> = new_failures
        .difference(&old_failures)
        .map(|criterion| (*criterion).to_string())
        .collect();
    let mut failures_removed: Vec<String> = old_failures
        .difference(&new_failures)
        .map(|criterion| (*criterion).to_string())
        .collect();
    failures_added.sort();
    failures_removed.sort();
    ReportDiff {
        verdict_changed,
        failures_added,
        failures_removed,
        supersedes: new.supersedes.as_ref() == Some(&old.id),
    }
}

/// Human renderer (`verify explain <id>` text side).
#[must_use]
pub fn explain_report(report: &StoredReport) -> String {
    let mut out = format!(
        "report {} — task {} round {} profile {}\nverdict: {}",
        report.id.0,
        report.task.as_string(),
        report.round,
        report.profile.name(),
        verdict_name(report.core.verdict),
    );
    if report.stale {
        out.push_str(" (STALE: artifact hashes moved; re-run required checks)");
    }
    if let Some(previous) = &report.supersedes {
        out.push_str(&format!("\nsupersedes: {}", previous.0));
    }
    for failure in &report.observed {
        out.push_str(&format!(
            "\nfailure[{}] artifact `{}`: {}",
            failure.criterion, failure.artifact, failure.error
        ));
        match failure.certainty {
            crate::attribution::Certainty::Direct => {
                out.push_str(&format!(
                    " — direct: {}",
                    failure
                        .producer
                        .as_ref()
                        .map(|producer| producer.as_string())
                        .unwrap_or_default()
                ));
            }
            crate::attribution::Certainty::Suspected => {
                out.push_str(&format!(
                    " — suspected ({} candidates)",
                    failure.candidates.len()
                ));
            }
        }
    }
    for guidance in &report.core.guidance {
        out.push_str(&format!(
            "\nguidance: {} → {} ({})",
            guidance.action,
            guidance.targets.join(", "),
            guidance.rationale
        ));
    }
    out.push_str(&format!(
        "\nevidence: {} records",
        report.core.evidence.len()
    ));
    out
}
