//! Telemetry: `code.mine`, `code.assess`, `code.adapt`, `code.assemble`,
//! `code.delivery` (§4 P7).

use serde::{Deserialize, Serialize};

/// One code-plane event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CodeEvent {
    /// Mining outcome.
    Mine {
        /// Candidates found.
        candidates: usize,
        /// Admitted.
        admitted: usize,
        /// Rejected with reason count.
        rejected_reason: String,
    },
    /// Assessment outcome.
    Assess {
        /// Suitable or not.
        result: String,
        /// Machine reason.
        reason: String,
    },
    /// Adaptation outcome.
    Adapt {
        /// Fields changed.
        changed_fields: Vec<String>,
        /// Carried tests retained / rewritten / dropped.
        tests_retained: usize,
        /// Rewritten count.
        tests_rewritten: usize,
        /// Dropped count.
        tests_dropped: usize,
    },
    /// Assembly outcome.
    Assemble {
        /// Requirements decomposed.
        requirements: usize,
        /// Candidates chosen.
        chosen: usize,
        /// Conflicts hit.
        conflicts: usize,
    },
    /// Delivery outcome.
    Delivery {
        /// Mean score.
        score: f64,
        /// Admissible count.
        admissible: usize,
        /// Zero-score rate.
        zero_reason: f64,
    },
}

/// In-memory sink for tests and the loop's event log writer.
#[derive(Debug, Default)]
pub struct Telemetry {
    events: Vec<CodeEvent>,
}

impl Telemetry {
    /// Empty sink.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one event.
    pub fn emit(&mut self, event: CodeEvent) {
        self.events.push(event);
    }

    /// All events.
    #[must_use]
    pub fn events(&self) -> &[CodeEvent] {
        &self.events
    }
}
