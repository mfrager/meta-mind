//! AgentFrame telemetry (§4 P12 Telemetry).

use serde::{Deserialize, Serialize};

/// One agent event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum AgentEvent {
    /// A pattern ran.
    Pattern {
        /// `review`, `voting`, or `planning`.
        kind: String,
        /// Iterations / rounds used.
        iterations: u32,
        /// What was selected (candidate id, plan id, …).
        selected: String,
    },
    /// Organizer decision.
    Organizer {
        /// Pool hit (a stored structure reused).
        pool_hit: bool,
        /// Structure chosen.
        structure: String,
        /// Outcome (`pass` / `fail`).
        outcome: String,
    },
    /// A revision round.
    Revision {
        /// Round number.
        round: u32,
        /// Nodes implicated.
        implicated: usize,
        /// Nodes preserved.
        preserved: usize,
        /// Nodes revised.
        revised: usize,
        /// Nodes re-run.
        rerun: usize,
    },
    /// A publish decision.
    Publish {
        /// Candidate id.
        candidate: String,
        /// Checks run.
        checks: Vec<String>,
        /// Verdict.
        verdict: String,
        /// Version assigned (empty when rejected).
        version: String,
    },
    /// Autonomy applied.
    Autonomy {
        /// Profile name.
        profile: String,
        /// Hint density emitted.
        hints: usize,
    },
}

/// Append-only event log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    events: Vec<AgentEvent>,
}

impl Telemetry {
    /// Empty log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one event.
    pub fn record(&mut self, event: AgentEvent) {
        self.events.push(event);
    }

    /// All events.
    #[must_use]
    pub fn events(&self) -> &[AgentEvent] {
        &self.events
    }
}
