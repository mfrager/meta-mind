//! DevFrame telemetry (§4 P6): activation, edit, message, execute,
//! diagnosis, and round events with a common envelope.

/// Telemetry event.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DevEvent {
    /// Activation planned.
    Activation {
        /// Components activated.
        size: usize,
    },
    /// Component edited.
    Edit {
        /// Component path.
        path: String,
        /// Edit kind (`modify` or `confirm`).
        kind: String,
    },
    /// Directed message sent.
    Message {
        /// Sender path.
        from: String,
        /// Recipient path.
        to: String,
        /// Template kind.
        kind: String,
    },
    /// Command executed.
    Execute {
        /// Command line.
        command: String,
        /// Exit code.
        exit: Option<i32>,
        /// Elapsed (ms).
        elapsed_ms: u64,
    },
    /// Diagnosis produced.
    Diagnosis {
        /// Implicated components.
        implicated: usize,
    },
    /// Round preserved-work accounting.
    Round {
        /// Round number.
        round: u32,
        /// Files preserved.
        preserved: usize,
        /// Files revised.
        revised: usize,
    },
}

/// Append-only telemetry log.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Telemetry {
    events: Vec<DevEvent>,
}

impl Telemetry {
    /// Empty log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one event.
    pub fn record(&mut self, event: DevEvent) {
        self.events.push(event);
    }

    /// All events.
    #[must_use]
    pub fn events(&self) -> &[DevEvent] {
        &self.events
    }
}
