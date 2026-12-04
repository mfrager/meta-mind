//! MathFrame telemetry (§4 P10 Telemetry).

use serde::{Deserialize, Serialize};

/// One math event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum MathEvent {
    /// Batched self-advertisement completed.
    Advertise {
        /// Contracts asked.
        contracts: usize,
        /// Main offers before the gate.
        main_offers: usize,
        /// Support offers before the gate.
        support_offers: usize,
    },
    /// Commitment gate applied.
    Gate {
        /// Demotions Main → Support.
        demotions: usize,
        /// Reasons (`NotOffered=…;UngroundedTarget=…`).
        reasons: String,
    },
    /// Ranking + runoff completed.
    Rank {
        /// Top contract ids, best first (up to 5).
        top_ids: Vec<String>,
        /// Runoff swaps.
        runoff_swaps: usize,
    },
    /// One Lean compilation.
    Compile {
        /// 1-based attempt.
        attempt: u32,
        /// Diagnostic count.
        errors: usize,
        /// Kernel accepted.
        succeeded: bool,
    },
    /// Cheat detected.
    Cheat {
        /// Kind name.
        kind: String,
    },
}

/// Append-only event log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    events: Vec<MathEvent>,
}

impl Telemetry {
    /// Empty log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one event.
    pub fn record(&mut self, event: MathEvent) {
        self.events.push(event);
    }

    /// All events.
    #[must_use]
    pub fn events(&self) -> &[MathEvent] {
        &self.events
    }
}
