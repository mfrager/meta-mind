//! NavigationFrame telemetry (§4 P9): partition, need, route, report,
//! recovery, and synthesis events.

use serde::{Deserialize, Serialize};

/// One navigation event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum NavEvent {
    /// The territory map was built.
    Partition {
        /// Territory count.
        territories: usize,
        /// Territory sizes, in map order.
        sizes: Vec<usize>,
    },
    /// The Need Graph changed.
    Need {
        /// Needs added (initial + revealed).
        added: usize,
        /// Descriptions narrowed.
        refined: usize,
        /// Duplicates merged.
        merged: usize,
        /// Needs resolved.
        resolved: usize,
        /// Needs partial.
        partial: usize,
        /// Stalls detected.
        stalled: usize,
    },
    /// One routing decision.
    Route {
        /// Need routed.
        need: String,
        /// Candidate count after the stage-1 bound.
        candidates: usize,
        /// Territory chosen.
        chosen: Option<String>,
        /// Fused stage-1 scores, best first.
        stage1_scores: Vec<f64>,
    },
    /// One worker report.
    Report {
        /// Need served.
        need: String,
        /// Evidence units.
        evidence: usize,
        /// Assessed coverage.
        progress: f64,
    },
    /// One recovery move.
    Recovery {
        /// `reframe`, `reroute`, or `fallback`.
        action: String,
        /// Need moved.
        need: String,
        /// Recovery count for this need.
        count: usize,
    },
    /// Synthesis completed.
    Synthesis {
        /// Claims emitted.
        claims: usize,
        /// Claims with evidence (always equal to claims here).
        supported: usize,
        /// Conflict pairs.
        conflicts: usize,
        /// Needs still open.
        residual: usize,
    },
}

/// Append-only event log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    events: Vec<NavEvent>,
}

impl Telemetry {
    /// Empty log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one event.
    pub fn record(&mut self, event: NavEvent) {
        self.events.push(event);
    }

    /// All events.
    #[must_use]
    pub fn events(&self) -> &[NavEvent] {
        &self.events
    }

    /// Count recovery events for one action.
    #[must_use]
    pub fn recoveries(&self, action: &str) -> usize {
        self.events
            .iter()
            .filter(|event| {
                matches!(event, NavEvent::Recovery { action: recorded, .. } if recorded == action)
            })
            .count()
    }

    /// Count routing decisions.
    #[must_use]
    pub fn routes(&self) -> usize {
        self.events
            .iter()
            .filter(|event| matches!(event, NavEvent::Route { .. }))
            .count()
    }
}
