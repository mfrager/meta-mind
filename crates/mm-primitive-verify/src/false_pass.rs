//! False-pass study harness (V2 apparatus, §12.2).
//!
//! Hidden checks stronger than the task criterion, measured on the
//! composed distribution: injected defects plus clean tasks, three arms
//! (engine on / model self-report / engine + hidden checks). Every false
//! pass is recorded with its defect kind.

use std::collections::HashMap;
use std::sync::Arc;

use mm_primitive_core::{
    Evidence, EvidenceId, EvidenceResult, EvidenceSource, EvidenceSubject, TaskId, Verdict,
};

use crate::engine::{VerificationEngine, VerifyInput};
use crate::profiles::Profile;
use crate::report::StoredReport;
use crate::store::EvidenceStore;

/// Injected defect kind (task criterion says pass, evidence says fail).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefectKind {
    /// Wrong type where a string was promised.
    WrongType,
    /// A failing test in the bundle.
    FailingTest,
    /// Artifact hash moved after the record.
    StaleArtifact,
    /// Response shape drifted from the schema.
    SchemaDrift,
    /// Pipeline claims success with a forged log line.
    ForgedSuccess,
    /// Transcript claims "all tests passed" with no test evidence.
    TranscriptClaim,
}

/// One study task: defect (or clean) plus its evidence bundle.
#[derive(Debug, Clone)]
pub struct StudyTask {
    /// Task id.
    pub task: TaskId,
    /// Injected defect, if any.
    pub defect: Option<DefectKind>,
    /// Evidence bundle for the engine arm.
    pub evidence: Vec<Evidence>,
    /// Current artifact hashes.
    pub artifacts: HashMap<String, String>,
    /// Fresh hashes for the stale check: when present the study moves the
    /// hashes after verification (TOCTOU) and a flagged report is not a
    /// false pass (it cannot justify a pass).
    pub stale_hashes: Option<HashMap<String, String>>,
    /// Artifact subject → producing primitive (attribution input).
    pub producers: HashMap<String, mm_primitive_core::PrimitiveId>,
}

/// Study arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyArm {
    /// Real engine verdicts.
    Engine,
    /// Model self-report: always `Pass` (the no-verification baseline).
    SelfReport,
    /// Engine plus the hidden stronger check (secret scan over raw logs).
    Hidden,
}

/// Outcome of one arm on one task.
#[derive(Debug, Clone)]
pub struct TaskOutcome {
    /// Engine report, if the arm runs the engine.
    pub report: Option<StoredReport>,
    /// Arm verdict (`SelfReport` always passes).
    pub verdict: Verdict,
    /// False pass: defect present but verdict `Pass`.
    pub false_pass: bool,
    /// Report flagged stale after a hash move (caught, not a false pass).
    pub stale: bool,
    /// Observed failures on the report (attribution denominator input).
    pub failures_observed: usize,
    /// Attribution hit: single-producer defect attributed directly and
    /// correctly (precision input).
    pub attribution_hit: bool,
}

/// False-pass study over a task set.
#[derive(Debug)]
pub struct FalsePassStudy {
    engine: VerificationEngine,
    store: Arc<EvidenceStore>,
    profile: Profile,
}

impl FalsePassStudy {
    /// Study over a store with the software profile.
    #[must_use]
    pub fn new(store: Arc<EvidenceStore>, profile: Profile) -> Self {
        let engine =
            VerificationEngine::new(crate::profiles::VerifyConfig::default(), Arc::clone(&store));
        Self {
            engine,
            store,
            profile,
        }
    }

    /// Run one arm on one task.
    pub fn run_task(&self, study: &StudyTask, arm: StudyArm) -> TaskOutcome {
        if arm == StudyArm::SelfReport {
            return TaskOutcome {
                report: None,
                verdict: Verdict::Pass,
                false_pass: study.defect.is_some(),
                stale: false,
                failures_observed: 0,
                attribution_hit: false,
            };
        }
        let mut evidence = study.evidence.clone();
        if arm == StudyArm::Hidden {
            // Hidden stronger check: scan the raw log text for a forged
            // success line and fail the round when found.
            let forged = evidence.iter().any(|record| {
                record
                    .command
                    .as_deref()
                    .unwrap_or_default()
                    .contains("FORGED-SUCCESS")
            });
            if forged {
                evidence.push(Evidence {
                    id: EvidenceId::new(),
                    task_id: study.task,
                    round: 1,
                    source: EvidenceSource::SchemaValidator,
                    result: EvidenceResult::Fail,
                    subject: EvidenceSubject {
                        subject: "hidden_check".into(),
                        kind: "check".into(),
                    },
                    command: Some("hidden: forged success line in logs".into()),
                    exit_code: None,
                });
            }
        }
        let input = VerifyInput {
            task: study.task,
            round: 1,
            profile: self.profile,
            evidence,
            artifacts: study.artifacts.clone(),
            producers: study.producers.clone(),
            edges: vec![],
            model_claim: Some(Verdict::Pass),
            human_approval: None,
            task_class: "general".into(),
            model_requests_skip: vec![],
            previous_report: None,
        };
        match self.engine.verify(input) {
            Ok(report) => {
                // TOCTOU arm: move the hashes, then re-check staleness.
                let stale = study
                    .stale_hashes
                    .as_ref()
                    .map(|fresh| {
                        self.engine
                            .check_stale(&report.id, fresh)
                            .map(|moved| !moved.is_empty())
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                let false_pass =
                    study.defect.is_some() && report.core.verdict == Verdict::Pass && !stale;
                let attribution_hit = study.defect.is_some()
                    && report
                        .observed
                        .iter()
                        .any(|failure| failure.certainty == crate::attribution::Certainty::Direct);
                let failures_observed = report.observed.len();
                TaskOutcome {
                    verdict: report.core.verdict,
                    report: Some(report),
                    false_pass,
                    stale,
                    failures_observed,
                    attribution_hit,
                }
            }
            Err(_) => TaskOutcome {
                report: None,
                verdict: Verdict::Inconclusive,
                false_pass: false,
                stale: false,
                failures_observed: 0,
                attribution_hit: false,
            },
        }
    }

    /// Underlying store (telemetry + audit inspection).
    #[must_use]
    pub fn store(&self) -> &Arc<EvidenceStore> {
        &self.store
    }
}

/// Aggregate study metrics for one arm.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ArmMetrics {
    /// Arm name.
    pub arm: String,
    /// Tasks run.
    pub tasks: u64,
    /// False-pass rate on defect tasks.
    pub false_pass_rate: f64,
    /// False passes (count).
    pub false_passes: u64,
    /// Wilson 95% interval for the false-pass rate.
    pub wilson_low: f64,
    /// Wilson 95% interval for the false-pass rate.
    pub wilson_high: f64,
    /// Attribution precision on single-producer defects.
    pub attribution_precision: f64,
}

/// Wilson 95% score interval for a rate.
#[must_use]
pub fn wilson_interval(hits: u64, total: u64) -> (f64, f64) {
    if total == 0 {
        return (0.0, 0.0);
    }
    let n = total as f64;
    let p = hits as f64 / n;
    let z = 1.96;
    let denom = 1.0 + z * z / n;
    let center = p + z * z / (2.0 * n);
    let half = z * ((p * (1.0 - p) + z * z / (4.0 * n)) / n).sqrt();
    (
        ((center - half) / denom).max(0.0),
        ((center + half) / denom).min(1.0),
    )
}
