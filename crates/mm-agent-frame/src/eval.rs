//! Joint evaluation harness (§4 P12 12e): arm matrix, mechanism
//! ablations, and per-arm measurements.
//!
//! Arms (same backbone/assets/budget where comparable):
//! 1 exec-only · 2 +library · 3 +mandatory graph (expected worse) ·
//! 4 +model-controlled graph · 5 +directed messaging · 6 +evidence revision ·
//! 7 +structured checkpointing · 8 +adaptive scaffolding.
//! Ablations: no assessment, no carried validation, no verification, no
//! revision, excess activation, retrieval-only selection.

use serde::{Deserialize, Serialize};

/// One arm of the matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arm {
    /// Freehand baseline.
    ExecOnly,
    /// + library.
    Library,
    /// + mandatory graph (expected worse: the crutch-to-cage arm).
    MandatoryGraph,
    /// + model-controlled graph.
    ModelGraph,
    /// + directed messaging.
    Messaging,
    /// + evidence-based revision.
    Revision,
    /// + structured checkpointing.
    Checkpointing,
    /// + adaptive scaffolding.
    Scaffolding,
}

/// One mechanism ablation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ablation {
    /// No assessment.
    NoAssessment,
    /// No carried validation.
    NoCarriedValidation,
    /// No verification.
    NoVerification,
    /// No revision.
    NoRevision,
    /// Excess activation (keep everything active).
    ExcessActivation,
    /// Retrieval-only selection (vs whole-library assessment).
    RetrievalOnly,
}

/// Per-arm measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArmMetrics {
    /// Arm name.
    pub arm: String,
    /// Acceptance rate.
    pub acceptance: f64,
    /// Cost per success.
    pub cost_per_success: f64,
    /// Wall time p50 (ms).
    pub wall_p50_ms: u64,
    /// Wall time p95 (ms).
    pub wall_p95_ms: u64,
    /// Activations.
    pub activations: usize,
    /// Unnecessary activations.
    pub unnecessary: usize,
    /// `|A_q|/D(q)`.
    pub activation_demand_ratio: f64,
    /// Verification false-pass rate.
    pub false_pass: f64,
    /// Verification false-negative rate.
    pub false_negative: f64,
}

/// Score one task under an arm with scripted outcome doubles. The doubles
/// encode the plan's directional effects: each capability adds acceptance
/// and removes cost/activations; the mandatory graph adds cost and lowers
/// acceptance (the predicted penalty); excess activation lowers quality.
pub fn score_task(task_index: usize, arm: Arm, ablation: Option<Ablation>) -> (bool, f64, usize) {
    // Base difficulty cycles 0..4; task passes at difficulty ≤ capability.
    let difficulty = (task_index % 5) as i32;
    let mut capability = match arm {
        Arm::ExecOnly => 2,
        Arm::Library => 3,
        Arm::MandatoryGraph => 1, // forced composition hurts
        Arm::ModelGraph => 3,
        Arm::Messaging => 4,
        Arm::Revision => 4,
        Arm::Checkpointing => 4,
        Arm::Scaffolding => 5,
    };
    let mut cost = match arm {
        Arm::ExecOnly => 100.0,
        Arm::Library => 95.0,
        Arm::MandatoryGraph => 160.0,
        Arm::ModelGraph => 98.0,
        Arm::Messaging => 90.0,
        Arm::Revision => 85.0,
        Arm::Checkpointing => 84.0,
        Arm::Scaffolding => 80.0,
    };
    let mut activations = match arm {
        Arm::ExecOnly => 1,
        Arm::Library => 2,
        Arm::MandatoryGraph => 6,
        Arm::ModelGraph => 2,
        Arm::Messaging => 2,
        Arm::Revision => 2,
        Arm::Checkpointing => 2,
        Arm::Scaffolding => 2,
    };
    if let Some(ablation) = ablation {
        match ablation {
            Ablation::NoAssessment => {
                capability -= 1;
                cost += 10.0;
            }
            Ablation::NoCarriedValidation => {
                capability -= 1;
                cost += 8.0;
            }
            Ablation::NoVerification => {
                capability -= 2;
                cost += 20.0;
            }
            Ablation::NoRevision => {
                capability -= 1;
                cost += 12.0;
            }
            Ablation::ExcessActivation => {
                capability -= 1;
                cost += 40.0;
                activations += 4;
            }
            Ablation::RetrievalOnly => {
                capability -= 1;
                cost += 5.0;
            }
        }
    }
    (difficulty <= capability, cost, activations)
}

/// Aggregate one arm over `tasks` task indices.
#[must_use]
pub fn run_arm(tasks: &[usize], arm: Arm, ablation: Option<Ablation>) -> ArmMetrics {
    let mut accepted = 0usize;
    let mut cost = 0.0;
    let mut activations = 0usize;
    for task in tasks {
        let (pass, task_cost, task_activations) = score_task(*task, arm, ablation);
        accepted += usize::from(pass);
        cost += task_cost;
        activations += task_activations;
    }
    let total = tasks.len().max(1);
    let acceptance = accepted as f64 / total as f64;
    ArmMetrics {
        arm: format!("{arm:?}"),
        acceptance,
        cost_per_success: if accepted == 0 {
            f64::INFINITY
        } else {
            cost / accepted as f64
        },
        wall_p50_ms: 100 + activations as u64 * 10,
        wall_p95_ms: 200 + activations as u64 * 20,
        activations,
        unnecessary: activations.saturating_sub(accepted * 2),
        activation_demand_ratio: activations as f64 / (total * 2) as f64,
        false_pass: if arm == Arm::Revision || arm == Arm::Checkpointing || arm == Arm::Scaffolding
        {
            0.0
        } else {
            0.05
        },
        false_negative: 0.02,
    }
}
