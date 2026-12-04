//! KnowledgeFrame telemetry (§4 P8): construct, selflearn, tasklearn, gate,
//! and activation events.

/// Telemetry event.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum KnowledgeEvent {
    /// Stage 1 completed (or one chunk of it).
    Construct {
        /// Regions partitioned.
        regions: usize,
        /// Entities identified.
        entities: usize,
        /// Units extracted.
        units: usize,
        /// Units rejected for missing support.
        uncited: usize,
    },
    /// Stage 2 completed.
    SelfLearn {
        /// Units added.
        added: usize,
        /// Units repaired.
        repaired: usize,
        /// Cross-entity links added.
        linked: usize,
    },
    /// Stage 3 completed.
    TaskLearn {
        /// Guidance tasks attempted.
        guidance_tasks: usize,
        /// Failing tasks before revision.
        failed: usize,
        /// Regions revised.
        regions_revised: usize,
    },
    /// A gate ran.
    Gate {
        /// `grounding` or `preservation`.
        gate: String,
        /// Rejections or lost meanings.
        rejected: usize,
        /// `pass`, `fail`, or `blocked`.
        result: String,
    },
    /// Activation served a query.
    Activation {
        /// Regions activated.
        regions: usize,
        /// Tokens used.
        budget_used: usize,
        /// True when only direct source evidence fit.
        fallback_to_source: bool,
    },
}

/// Append-only telemetry log.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Telemetry {
    events: Vec<KnowledgeEvent>,
}

impl Telemetry {
    /// Empty log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one event.
    pub fn record(&mut self, event: KnowledgeEvent) {
        self.events.push(event);
    }

    /// All events.
    #[must_use]
    pub fn events(&self) -> &[KnowledgeEvent] {
        &self.events
    }
}
