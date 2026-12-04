//! Library development: offline deficiency mining + matched A/B runs,
//! and the online path with a human review queue (§4 P11 design 9–9a).

use serde::{Deserialize, Serialize};

/// One failed trajectory (offline mining input).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailedTrajectory {
    /// Task id.
    pub task: String,
    /// Failing check names.
    pub failed_checks: Vec<String>,
    /// Free-text deficiency note.
    pub note: String,
}

/// A deficiency cluster: trajectories sharing a failing check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeficiencyCluster {
    /// The shared failing check.
    pub check: String,
    /// Task ids in the cluster.
    pub tasks: Vec<String>,
}

/// Cluster failed trajectories by failing check (deterministic).
#[must_use]
pub fn cluster_deficiencies(trajectories: &[FailedTrajectory]) -> Vec<DeficiencyCluster> {
    let mut by_check: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for trajectory in trajectories {
        for check in &trajectory.failed_checks {
            by_check
                .entry(check.clone())
                .or_default()
                .push(trajectory.task.clone());
        }
    }
    by_check
        .into_iter()
        .map(|(check, mut tasks)| {
            tasks.sort();
            tasks.dedup();
            DeficiencyCluster { check, tasks }
        })
        .collect()
}

/// Matched A/B run outcome on one development task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchedRun {
    /// Task id.
    pub task: String,
    /// Pass without the candidate.
    pub baseline_pass: bool,
    /// Pass with the candidate.
    pub candidate_pass: bool,
}

/// Mean delta of a matched run set: fraction improved minus regressed.
#[must_use]
pub fn matched_delta(runs: &[MatchedRun]) -> f64 {
    if runs.is_empty() {
        return 0.0;
    }
    let mut improved = 0usize;
    let mut regressed = 0usize;
    for run in runs {
        match (run.baseline_pass, run.candidate_pass) {
            (false, true) => improved += 1,
            (true, false) => regressed += 1,
            _ => {}
        }
    }
    (improved as f64 - regressed as f64) / runs.len() as f64
}
