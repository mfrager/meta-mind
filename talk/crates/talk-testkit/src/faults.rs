//! Injected faults for failure-path tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Failure kinds that fixtures and services can inject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultKind {
    RdfCommit,
    CcrOpen,
    ModelError,
    ModelTimeout,
    EarlyStreamClose,
    HoldTask,
}

/// A fault queue. `fail_next` arms one failure; `consume` checks and clears it.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    counts: Arc<Mutex<HashMap<FaultKind, usize>>>,
}

impl Faults {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Arm one failure of the given kind.
    pub fn fail_next(&self, kind: FaultKind) {
        let mut counts = self.counts.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *counts.entry(kind).or_insert(0) += 1;
    }

    /// Arm one failure of the given kind a set number of times.
    pub fn fail_next_times(&self, kind: FaultKind, times: usize) {
        let mut counts = self.counts.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *counts.entry(kind).or_insert(0) += times;
    }

    /// Return true once per armed failure, then clear that failure.
    pub fn consume(&self, kind: FaultKind) -> bool {
        let mut counts = self.counts.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match counts.get_mut(&kind) {
            Some(remaining) if *remaining > 0 => {
                *remaining -= 1;
                true
            }
            _ => false,
        }
    }

    /// True while at least one failure of this kind is armed.
    #[must_use]
    pub fn is_armed(&self, kind: FaultKind) -> bool {
        let counts = self.counts.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        counts.get(&kind).copied().unwrap_or(0) > 0
    }

    /// Remove all armed failures.
    pub fn reset(&self) {
        self.counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}
