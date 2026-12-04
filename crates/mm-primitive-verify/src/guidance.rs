//! Revision guidance: machine-usable actions Phase 5 consumes directly.
//!
//! The mapping is deterministic: the same failure always yields the same
//! action. Actions serialize to the plan's names (`Replan`, `Rebind`,
//! `Reactivate`, `ActivateNew`, `RequestClarification`, `Escalate`).

use mm_primitive_core::RevisionGuidance;

use crate::attribution::{Certainty, ObservedFailure};

/// Guidance action (plan §4 P4 design item 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GuidanceAction {
    /// Change a node's localized request and re-run.
    Replan,
    /// Rebind values/inputs for the same primitive.
    Rebind,
    /// Re-activate the implicated primitive with new context.
    Reactivate,
    /// Activate a newly implicated primitive.
    ActivateNew,
    /// Ask the user/operator for the missing input.
    RequestClarification,
    /// Route to a human: policy, destructive, or unknown scope.
    Escalate,
}

impl GuidanceAction {
    /// Plan name.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Replan => "Replan",
            Self::Rebind => "Rebind",
            Self::Reactivate => "Reactivate",
            Self::ActivateNew => "ActivateNew",
            Self::RequestClarification => "RequestClarification",
            Self::Escalate => "Escalate",
        }
    }
}

/// Build one guidance record per observed failure.
#[must_use]
pub fn build_guidance(failure: &ObservedFailure) -> RevisionGuidance {
    let (action, targets, rationale) = match failure.certainty {
        Certainty::Direct => {
            let target = failure
                .producer
                .as_ref()
                .map(|producer| producer.as_string())
                .unwrap_or_else(|| failure.artifact.clone());
            if failure.criterion == "need_input" || failure.criterion == "clarification" {
                (
                    GuidanceAction::RequestClarification,
                    vec![failure.artifact.clone()],
                    format!("missing input for `{}`: ask, then resume", failure.artifact),
                )
            } else {
                (
                    GuidanceAction::Reactivate,
                    vec![target],
                    format!(
                        "`{}` failed in `{}`: re-activate with the error as context",
                        failure.criterion, failure.artifact
                    ),
                )
            }
        }
        Certainty::Suspected => {
            if failure.candidates.is_empty() {
                (
                    GuidanceAction::Escalate,
                    vec![failure.artifact.clone()],
                    format!(
                        "no candidate producer for `{}`: route to a human",
                        failure.artifact
                    ),
                )
            } else {
                (
                    GuidanceAction::Replan,
                    failure.candidates.iter().map(|id| id.as_string()).collect(),
                    format!("suspected producers ranked: {}", failure.rationale),
                )
            }
        }
    };
    RevisionGuidance {
        action: action.name().into(),
        targets,
        rationale,
    }
}
