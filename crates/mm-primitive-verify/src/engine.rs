//! Verification engine: pure, deterministic verdicts over evidence.
//!
//! [`VerificationEngine::verify`] takes collected evidence plus the current
//! artifact hashes and returns an immutable report. The model cannot
//! override the verdict: `model_claim` is recorded and ignored for the
//! outcome, mandatory skips are recorded and ignored, and stale pins fail
//! the re-check instead of passing it.

use std::collections::HashMap;

use mm_primitive_core::{
    Evidence, EvidenceResult, EvidenceSource, TaskId, Verdict, VerificationReport,
};

use crate::attribution::{attribute_failure, Certainty};
use crate::guidance::build_guidance;
use crate::policy::{MandatoryPolicy, PolicyGate};
use crate::profiles::{CheckId, Profile, VerifyConfig};
use crate::report::{ReportId, StoredReport};
use crate::store::{ArtifactSnapshot, EvidenceStore};
use crate::verdict::{combine_verdict, CheckOutcome};

/// Human approval: first-class evidence with recorded identity.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HumanApproval {
    /// Approver identity (service identity, never a user email).
    pub approver: String,
    /// Scope the approval covers (subject or `*`).
    pub scope: String,
    /// Seconds since the Unix epoch.
    pub at_epoch_s: u64,
}

/// One verification input (task state + evidence + policy context).
#[derive(Debug, Clone)]
pub struct VerifyInput {
    /// Task under verification.
    pub task: TaskId,
    /// Round under verification.
    pub round: u32,
    /// Profile to check.
    pub profile: Profile,
    /// Collected evidence for this round.
    pub evidence: Vec<Evidence>,
    /// Current artifact hashes (subject → hash) for staleness + pinning.
    pub artifacts: HashMap<String, String>,
    /// Artifact subject → producing primitive (attribution).
    pub producers: HashMap<String, mm_primitive_core::PrimitiveId>,
    /// (upstream, downstream) artifact edges (attribution).
    pub edges: Vec<(String, String)>,
    /// Model self-assessment: recorded, never overrides the verdict (O8).
    pub model_claim: Option<Verdict>,
    /// Human approval, if any.
    pub human_approval: Option<HumanApproval>,
    /// Task class for mandatory checks.
    pub task_class: String,
    /// Model instructions asking to skip checks (override attempts, O13).
    pub model_requests_skip: Vec<String>,
    /// Previous report this re-check supersedes, if any.
    pub previous_report: Option<ReportId>,
}

/// Engine errors (infrastructure, never verdicts).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    /// Store rejected the report (phantom artifact/evidence).
    #[error(transparent)]
    Store(#[from] crate::store::StoreError),
}

/// Deterministic verification engine (no I/O; collectors run outside).
#[derive(Debug)]
pub struct VerificationEngine {
    config: VerifyConfig,
    store: std::sync::Arc<EvidenceStore>,
}

impl VerificationEngine {
    /// Engine over a store with host config.
    #[must_use]
    pub fn new(config: VerifyConfig, store: std::sync::Arc<EvidenceStore>) -> Self {
        Self { config, store }
    }

    /// Verify one round. Records evidence + artifact pins, writes an
    /// immutable report, and returns it. Pure over its input except the
    /// store write (which validates NC13).
    pub fn verify(&self, input: VerifyInput) -> Result<StoredReport, VerifyError> {
        // Pin current artifact hashes first (stale detection compares these).
        for (subject, hash) in &input.artifacts {
            self.store.pin_artifact(ArtifactSnapshot {
                task: input.task,
                subject: subject.clone(),
                hash: hash.clone(),
            });
        }
        for evidence in &input.evidence {
            let mut stamped = evidence.clone();
            stamped.task_id = input.task;
            stamped.round = input.round;
            self.store.record(stamped);
        }

        let required = self.config.checks_for(input.profile);
        let mandatory = MandatoryPolicy::for_class(&input.task_class).required();

        // Group evidence by check: subjects naming a required check bind
        // to it, anything else groups under its source. Owned clones keep
        // approval injection simple.
        // Known check names: required plus mandatory (a `secret_scan`
        // subject binds to its check even when the profile does not list
        // it — the mandatory gate looks it up by the same key).
        let mut known: Vec<CheckId> = required.clone();
        known.extend(mandatory.iter().cloned());
        let mut by_check: HashMap<String, Vec<Evidence>> = HashMap::new();
        for evidence in &input.evidence {
            by_check
                .entry(check_key(&known, evidence))
                .or_default()
                .push(evidence.clone());
        }
        // Human approval is first-class evidence with recorded identity:
        // it lands in the store and satisfies the checks in its scope
        // (a named check, or every required check for `*`).
        let mut approval_ids = Vec::new();
        if let Some(approval) = &input.human_approval {
            for check in &required {
                if approval.scope != "*" && approval.scope != check.0 {
                    continue;
                }
                let record = Evidence {
                    id: mm_primitive_core::EvidenceId::new(),
                    task_id: input.task,
                    round: input.round,
                    source: EvidenceSource::HumanApproval,
                    result: EvidenceResult::Pass,
                    subject: mm_primitive_core::EvidenceSubject {
                        subject: check.0.clone(),
                        kind: "approval".into(),
                    },
                    command: Some(format!(
                        "approved by {} at {}",
                        approval.approver, approval.at_epoch_s
                    )),
                    exit_code: None,
                };
                approval_ids.push(record.id);
                self.store.record(record.clone());
                by_check.entry(check.0.clone()).or_default().push(record);
            }
        }

        let mut outcomes = Vec::new();
        for check in &required {
            let records = by_check.get(&check.0);
            let outcome = match records {
                None => CheckOutcome {
                    check: check.clone(),
                    required: true,
                    result: EvidenceResult::Inconclusive,
                    conflict: false,
                },
                Some(records) => {
                    let mut results: Vec<EvidenceResult> =
                        records.iter().map(|evidence| evidence.result).collect();
                    results.sort_by_key(|result| *result as u8);
                    results.dedup();
                    let conflict = results.contains(&EvidenceResult::Pass)
                        && results.contains(&EvidenceResult::Fail);
                    let result = if conflict || results.contains(&EvidenceResult::Fail) {
                        EvidenceResult::Fail
                    } else if results.iter().all(|result| {
                        matches!(result, EvidenceResult::Pass | EvidenceResult::Warning)
                    }) {
                        EvidenceResult::Pass
                    } else {
                        EvidenceResult::Inconclusive
                    };
                    CheckOutcome {
                        check: check.clone(),
                        required: true,
                        result,
                        conflict,
                    }
                }
            };
            outcomes.push(outcome);
        }
        // Optional checks ride along for the report but never move the verdict.
        for (key, records) in &by_check {
            if required.iter().any(|check| &check.0 == key) {
                continue;
            }
            let result = records
                .iter()
                .map(|evidence| evidence.result)
                .find(|result| *result == EvidenceResult::Fail)
                .unwrap_or(EvidenceResult::Pass);
            outcomes.push(CheckOutcome {
                check: CheckId(key.clone()),
                required: false,
                result,
                conflict: false,
            });
        }

        // Mandatory gate (O13): missing mandatory evidence fails the round.
        // Model skip requests are recorded in the audit log and ignored.
        if !input.model_requests_skip.is_empty() {
            self.store.record_event(
                &input.task,
                format!(
                    "mandatory_override_attempted:{}",
                    input.model_requests_skip.join(",")
                ),
            );
        }
        let mut missing_mandatory = Vec::new();
        for check in &mandatory {
            if !by_check.contains_key(&check.0) {
                missing_mandatory.push(check.clone());
            }
        }
        let gate = if missing_mandatory.is_empty() {
            PolicyGate::Satisfied
        } else {
            PolicyGate::MissingMandatory {
                missing: missing_mandatory,
            }
        };
        let mut verdict = combine_verdict(&outcomes);
        if !matches!(gate, PolicyGate::Satisfied) {
            verdict = Verdict::Fail;
        }

        // Failures + attribution + guidance (O9-inputs for Phase 5).
        let mut observed = Vec::new();
        for outcome in &outcomes {
            if !outcome.required || (outcome.result != EvidenceResult::Fail && !outcome.conflict) {
                continue;
            }
            let error = by_check
                .get(&outcome.check.0)
                .map(|records| {
                    records
                        .iter()
                        .filter(|evidence| evidence.result == EvidenceResult::Fail)
                        .map(|evidence| {
                            evidence
                                .command
                                .clone()
                                .unwrap_or_else(|| format!("{} failed", outcome.check.0))
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .unwrap_or_else(|| format!("{} failed", outcome.check.0));
            // The artifact under test is the one the error names when it
            // names exactly one producer subject, else the check-implied
            // pinned subject (S15 keeps both in the task).
            let artifact =
                primary_artifact(&error, &input.producers, &outcome.check.0, &input.artifacts);
            observed.push(attribute_failure(
                &outcome.check.0,
                &artifact,
                &error,
                &input.producers,
                &input.edges,
            ));
        }
        // Conflicting evidence fails with both records kept.
        let guidance: Vec<mm_primitive_core::RevisionGuidance> =
            observed.iter().map(build_guidance).collect();
        let implicated = observed
            .iter()
            .flat_map(|failure| failure.implicated())
            .collect();

        let mut failures: Vec<String> = observed
            .iter()
            .map(|failure| {
                format!(
                    "{} on {} ({})",
                    failure.criterion,
                    failure.artifact,
                    match failure.certainty {
                        Certainty::Direct => "direct",
                        Certainty::Suspected => "suspected",
                    }
                )
            })
            .collect();
        failures.sort();
        failures.dedup();

        let mut evidence_ids: Vec<mm_primitive_core::EvidenceId> =
            input.evidence.iter().map(|evidence| evidence.id).collect();
        evidence_ids.extend(approval_ids);
        let core = VerificationReport {
            verdict,
            failures,
            implicated,
            guidance,
            evidence: evidence_ids,
        };
        let report = StoredReport {
            id: ReportId::new(),
            task: input.task,
            round: input.round,
            profile: input.profile,
            core,
            observed,
            artifact_hashes: input.artifacts.clone(),
            supersedes: input.previous_report.clone(),
            stale: false,
        };
        let id = self.store.write_report(report.clone())?;
        let mut stored = report;
        stored.id = id;
        Ok(stored)
    }

    /// Re-check: compare fresh hashes against the pinned ones; on mismatch
    /// mark the report stale (it cannot justify a pass) and report which
    /// subjects moved.
    pub fn check_stale(
        &self,
        id: &crate::report::ReportId,
        fresh: &HashMap<String, String>,
    ) -> Result<Vec<String>, VerifyError> {
        let report = self.store.get_report(id)?;
        let moved: Vec<String> = report
            .artifact_hashes
            .iter()
            .filter(|(subject, pinned)| fresh.get(*subject) != Some(pinned))
            .map(|(subject, _)| subject.clone())
            .collect();
        if !moved.is_empty() {
            self.store.mark_stale(id)?;
        }
        Ok(moved)
    }
}

/// Map evidence to its check: subjects naming a required check bind to it,
/// anything else groups by source name.
fn check_key(required: &[CheckId], evidence: &Evidence) -> String {
    if required
        .iter()
        .any(|check| check.0 == evidence.subject.subject)
    {
        return evidence.subject.subject.clone();
    }
    // Source-scoped fallback: `source:<subject>`.
    format!("{:?}:{}", evidence.source, evidence.subject.subject).to_lowercase()
}

/// Artifact under test: the single producer subject named by the error
/// text, else the implied pinned subject for the check.
fn primary_artifact(
    error: &str,
    producers: &HashMap<String, mm_primitive_core::PrimitiveId>,
    check: &str,
    artifacts: &HashMap<String, String>,
) -> String {
    let lowered = error.to_lowercase();
    let mut named: Vec<&String> = producers
        .keys()
        .filter(|subject| {
            let needle = subject.to_lowercase();
            !needle.is_empty() && lowered.contains(&needle)
        })
        .collect();
    named.sort();
    named.dedup();
    if named.len() == 1 {
        return named[0].clone();
    }
    implied_artifact(check, artifacts)
}

/// Implied artifact for a check: the first pinned subject containing the
/// check name, else the check name itself (NC13 rejects truly unknown ones
/// at write only when no pin exists — the engine pins inputs first).
fn implied_artifact(check: &str, artifacts: &HashMap<String, String>) -> String {
    let mut subjects: Vec<&String> = artifacts.keys().collect();
    subjects.sort();
    subjects
        .into_iter()
        .find(|subject| subject.contains(check))
        .cloned()
        .unwrap_or_else(|| check.into())
}
