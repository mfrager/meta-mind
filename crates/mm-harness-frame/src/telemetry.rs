//! HarnessFrame telemetry (§4 P11 Telemetry).

use serde::{Deserialize, Serialize};

/// One harness event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HarnessEvent {
    /// Composition decided.
    Compose {
        /// Intent ops (empty when seed kept).
        intent: Vec<String>,
        /// Seed kept.
        kept_seed: bool,
        /// Rationale.
        rationale: String,
    },
    /// Compilation finished.
    Compile {
        /// Passes run.
        passes: usize,
        /// Diagnostics emitted.
        diagnostics: usize,
        /// Fell back to seed.
        fallback: bool,
    },
    /// One op ran.
    Run {
        /// Op id.
        op: String,
        /// Trigger (shell command or in-run check).
        trigger: String,
        /// Effect.
        effect: String,
    },
    /// Guard enforced.
    Guard {
        /// Protected paths.
        protected: Vec<String>,
        /// Changed by the actor.
        changed: Vec<String>,
        /// Restored.
        restored: Vec<String>,
    },
    /// Admission decided.
    Admission {
        /// Op id.
        op: String,
        /// Mechanism tests green.
        tests: bool,
        /// Matched delta.
        delta: f64,
        /// Accepted.
        accepted: bool,
    },
}

/// Append-only event log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    events: Vec<HarnessEvent>,
}

impl Telemetry {
    /// Empty log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one event.
    pub fn record(&mut self, event: HarnessEvent) {
        self.events.push(event);
    }

    /// All events.
    #[must_use]
    pub fn events(&self) -> &[HarnessEvent] {
        &self.events
    }
}
