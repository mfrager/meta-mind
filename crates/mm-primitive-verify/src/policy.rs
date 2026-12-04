//! Host-mandatory check policy (O13): boundaries the model cannot waive.
//!
//! Mandatory checks run regardless of model request: a model instruction
//! to skip them is recorded as an override attempt and ignored. The
//! mandatory set is host-owned configuration, never prompt content.

use crate::profiles::CheckId;

/// Mandatory check kinds the host always enforces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MandatoryPolicy {
    /// Task class (`web`, `repo-change`, `general`, ...).
    pub task_class: String,
    /// Extra host checks beyond the built-in secret scan.
    pub extra: Vec<CheckId>,
}

impl MandatoryPolicy {
    /// Policy for a task class.
    #[must_use]
    pub fn for_class(task_class: &str) -> Self {
        Self {
            task_class: task_class.into(),
            extra: Vec::new(),
        }
    }

    /// Full mandatory set: built-in secret scan plus class extras.
    /// The model cannot shrink this list (O13).
    #[must_use]
    pub fn required(&self) -> Vec<CheckId> {
        let mut checks = vec![CheckId("secret_scan".into())];
        checks.extend(self.extra.iter().cloned());
        checks
    }
}

/// Policy gate decision for one verification input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyGate {
    /// All mandatory evidence present (or collected now).
    Satisfied,
    /// Mandatory evidence missing: names the missing checks. The verdict
    /// cannot be `Pass` until they land (`block` policy).
    MissingMandatory {
        /// Missing check ids.
        missing: Vec<CheckId>,
    },
    /// The model asked to skip mandatory checks; recorded and ignored.
    /// Carries the underlying gate state.
    OverrideAttempted {
        /// Requested skips (for the audit trail).
        requested: Vec<String>,
    },
}
