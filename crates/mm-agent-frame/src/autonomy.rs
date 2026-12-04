//! Adaptive autonomy (§4 P12 12d).
//!
//! A profile affects only scaffolding: discovery hint density, dependency
//! suggestions, feedback verbosity, skeleton proposals. It never changes the
//! loop, the tool set, verification authority, or safety — the property test
//! pins verdict invariance across profiles.

use serde::{Deserialize, Serialize};

/// Guidance tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Guidance {
    /// Minimal scaffolding (default).
    Minimal,
    /// Moderate scaffolding.
    Moderate,
    /// Structured scaffolding.
    Structured,
}

/// Capability-aware profile: model × task class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutonomyProfile {
    /// Model id.
    pub model_id: String,
    /// Reasoning tier.
    pub reasoning_tier: String,
    /// Guidance tier.
    pub guidance: Guidance,
}

/// Scaffolding decisions derived from a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scaffolding {
    /// Discovery hint density (0–10).
    pub hint_density: u32,
    /// Suggest dependencies.
    pub suggest_dependencies: bool,
    /// Feedback verbosity (0–10).
    pub feedback_verbosity: u32,
    /// Propose a graph skeleton.
    pub propose_skeleton: bool,
}

/// Apply a profile: scaffolding only.
#[must_use]
pub fn apply_profile(profile: &AutonomyProfile) -> Scaffolding {
    match profile.guidance {
        Guidance::Minimal => Scaffolding {
            hint_density: 1,
            suggest_dependencies: false,
            feedback_verbosity: 1,
            propose_skeleton: false,
        },
        Guidance::Moderate => Scaffolding {
            hint_density: 4,
            suggest_dependencies: true,
            feedback_verbosity: 4,
            propose_skeleton: false,
        },
        Guidance::Structured => Scaffolding {
            hint_density: 8,
            suggest_dependencies: true,
            feedback_verbosity: 8,
            propose_skeleton: true,
        },
    }
}

/// Empirical selection input: recorded metrics per model × task class.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelMetrics {
    /// Primitive pick rate.
    pub pick_rate: f64,
    /// Missed-dependency rate.
    pub missed_dependencies: f64,
    /// Verification catch rate.
    pub catch_rate: f64,
    /// Cost per success.
    pub cost_per_success: f64,
}

/// Select guidance empirically: structured when the model misses
/// dependencies often, moderate when hints are cheap and picks are poor,
/// minimal otherwise. Default `Minimal`.
#[must_use]
pub fn select_guidance(_model: &str, metrics: &ModelMetrics) -> Guidance {
    if metrics.missed_dependencies >= 0.3 {
        Guidance::Structured
    } else if metrics.pick_rate < 0.5 {
        Guidance::Moderate
    } else {
        Guidance::Minimal
    }
}
