//! Evidence store: records, artifact pins, immutable reports.
//!
//! The store is the authority verification reads (O8). Report writes are
//! validated: every cited artifact must exist in the store (NC13 — a
//! report citing a phantom artifact is rejected at write, never stored).

use std::collections::HashMap;
use std::sync::Mutex;

use mm_primitive_core::{Evidence, EvidenceId, TaskId};

use crate::report::{verdict_name, ReportId, StoredReport};

/// Pinned artifact hash at verification time (stale detection compares
/// these against fresh hashes on re-check).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArtifactSnapshot {
    /// Task scope.
    pub task: TaskId,
    /// Artifact subject (`component:payments`, `artifact:report.json`).
    pub subject: String,
    /// Content hash (`sha256:...`).
    pub hash: String,
}

/// Store errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// NC13: report cites an artifact the store has never seen.
    #[error("report cites unknown artifact `{0}` (NC13: phantom evidence rejected)")]
    PhantomArtifact(String),
    /// Unknown evidence id referenced by a report.
    #[error("report cites unknown evidence `{0}`")]
    PhantomEvidence(String),
    /// Unknown report id.
    #[error("unknown verification report `{0}`")]
    UnknownReport(String),
    /// Report payload too large (bounded store surface).
    #[error("report payload exceeds 1 MiB")]
    TooLarge,
}

/// Bounded in-memory evidence + report store.
#[derive(Debug, Default)]
pub struct EvidenceStore {
    evidence: Mutex<HashMap<String, Evidence>>,
    artifacts: Mutex<HashMap<(String, String), ArtifactSnapshot>>,
    reports: Mutex<HashMap<String, StoredReport>>,
    verifications: Mutex<Vec<(String, String)>>,
    events: Mutex<Vec<(String, String)>>,
}

impl EvidenceStore {
    /// Empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one evidence (id-keyed; re-record overwrites).
    pub fn record(&self, evidence: Evidence) {
        self.evidence
            .lock()
            .expect("evidence lock")
            .insert(evidence.id.0.to_string(), evidence);
    }

    /// Fetch evidence by id.
    #[must_use]
    pub fn get_evidence(&self, id: &EvidenceId) -> Option<Evidence> {
        self.evidence
            .lock()
            .expect("evidence lock")
            .get(&id.0.to_string())
            .cloned()
    }

    /// All evidence for a task (insertion order is not kept; callers sort).
    #[must_use]
    pub fn evidence_for_task(&self, task: &TaskId) -> Vec<Evidence> {
        let key = task.to_string();
        let mut out: Vec<Evidence> = self
            .evidence
            .lock()
            .expect("evidence lock")
            .values()
            .filter(|evidence| evidence.task_id.to_string() == key)
            .cloned()
            .collect();
        out.sort_by_key(|evidence| evidence.id.0);
        out
    }

    /// Pin an artifact hash for a task.
    pub fn pin_artifact(&self, snapshot: ArtifactSnapshot) {
        self.artifacts.lock().expect("artifact lock").insert(
            (snapshot.task.to_string(), snapshot.subject.clone()),
            snapshot,
        );
    }

    /// Current pinned hash for a subject, if any.
    #[must_use]
    pub fn pinned_hash(&self, task: &TaskId, subject: &str) -> Option<String> {
        self.artifacts
            .lock()
            .expect("artifact lock")
            .get(&(task.to_string(), subject.to_string()))
            .map(|snapshot| snapshot.hash.clone())
    }

    /// Known artifact subjects for a task.
    #[must_use]
    pub fn known_artifacts(&self, task: &TaskId) -> Vec<String> {
        let prefix = task.to_string();
        self.artifacts
            .lock()
            .expect("artifact lock")
            .keys()
            .filter(|(task_key, _)| task_key == &prefix)
            .map(|(_, subject)| subject.clone())
            .collect()
    }

    /// Write an immutable report. Rejects phantom artifacts (NC13) and
    /// phantom evidence ids before anything lands.
    pub fn write_report(&self, report: StoredReport) -> Result<ReportId, StoreError> {
        let known: std::collections::HashSet<String> =
            self.known_artifacts(&report.task).into_iter().collect();
        for subject in report.artifact_subjects() {
            if !known.contains(subject) {
                return Err(StoreError::PhantomArtifact(subject.clone()));
            }
        }
        {
            let evidence = self.evidence.lock().expect("evidence lock");
            for id in &report.core.evidence {
                if !evidence.contains_key(&id.0.to_string()) {
                    return Err(StoreError::PhantomEvidence(id.0.to_string()));
                }
            }
        }
        if serde_json::to_string(&report)
            .map(|text| text.len())
            .unwrap_or(usize::MAX)
            > 1_048_576
        {
            return Err(StoreError::TooLarge);
        }
        let id = report.id.clone();
        self.verifications
            .lock()
            .expect("telemetry lock")
            .push((report.profile_name(), verdict_name(report.core.verdict)));
        self.reports
            .lock()
            .expect("report lock")
            .insert(id.0.clone(), report);
        Ok(id)
    }

    /// Fetch a report by id.
    pub fn get_report(&self, id: &ReportId) -> Result<StoredReport, StoreError> {
        self.reports
            .lock()
            .expect("report lock")
            .get(&id.0)
            .cloned()
            .ok_or_else(|| StoreError::UnknownReport(id.0.clone()))
    }

    /// Mark a report stale (hashes moved under it). Stale reports stay
    /// readable but cannot justify a pass.
    pub fn mark_stale(&self, id: &ReportId) -> Result<(), StoreError> {
        let mut reports = self.reports.lock().expect("report lock");
        let report = reports
            .get_mut(&id.0)
            .ok_or_else(|| StoreError::UnknownReport(id.0.clone()))?;
        report.stale = true;
        Ok(())
    }

    /// Telemetry: `(profile, verdict)` per verification run
    /// (`internal.action{verification,...}` source).
    #[must_use]
    pub fn telemetry(&self) -> Vec<(String, String)> {
        self.verifications.lock().expect("telemetry lock").clone()
    }

    /// Audit event for a task (override attempts, stale markings).
    pub fn record_event(&self, task: &TaskId, event: String) {
        self.events
            .lock()
            .expect("event lock")
            .push((task.to_string(), event));
    }

    /// Audit events for a task.
    #[must_use]
    pub fn events_for_task(&self, task: &TaskId) -> Vec<String> {
        let key = task.to_string();
        self.events
            .lock()
            .expect("event lock")
            .iter()
            .filter(|(task_key, _)| task_key == &key)
            .map(|(_, event)| event.clone())
            .collect()
    }
}
