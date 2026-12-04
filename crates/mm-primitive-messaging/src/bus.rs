//! In-process directed-message bus (O5).
//!
//! Send is verbatim: the exact [`PrimitiveMessage`] is queued for the
//! recipient, never rewritten. A message to a not-yet-activated primitive
//! is queued with a warning and delivered on activation within the round.
//! Queues are bounded (message-storm guard); ids dedupe.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use mm_primitive_core::{PrimitiveId, PrimitiveMessage};

/// Max queued messages per recipient (storm bound).
pub const MAX_QUEUE_PER_RECIPIENT: usize = 100;

/// Outcome of [`MessageBus::send`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    /// Recipient active; queued for drain.
    Delivered,
    /// Recipient not yet activated; queued with a warning, delivered on
    /// activation if within the round.
    QueuedUnactivated {
        /// Human-bounded warning.
        warning: String,
    },
    /// Id already seen; the duplicate was dropped.
    Duplicate,
}

/// Bus failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BusError {
    /// Per-recipient queue bound exceeded.
    #[error("message storm: queue for `{0}` exceeds {1} (bound)")]
    Storm(String, usize),
}

#[derive(Debug, Default)]
struct BusState {
    pending: HashMap<String, Vec<PrimitiveMessage>>,
    seen: HashSet<String>,
    acked: HashSet<String>,
}

/// Directed-message bus.
#[derive(Debug, Default)]
pub struct MessageBus {
    state: Mutex<BusState>,
    activated: Mutex<HashSet<String>>,
}

impl MessageBus {
    /// Empty bus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark a primitive activated; queued messages become drainable.
    pub fn activate(&self, primitive: &PrimitiveId) {
        self.activated
            .lock()
            .expect("bus lock")
            .insert(primitive.as_string());
    }

    /// Whether the primitive is activated.
    #[must_use]
    pub fn is_activated(&self, primitive: &PrimitiveId) -> bool {
        self.activated
            .lock()
            .expect("bus lock")
            .contains(&primitive.as_string())
    }

    /// Send one message verbatim. Never rewrites the payload; dedupes by
    /// id; bounds each recipient queue.
    pub fn send(&self, message: PrimitiveMessage) -> Result<SendOutcome, BusError> {
        let key = message.to.as_string();
        let id = message.id.0.to_string();
        let mut state = self.state.lock().expect("bus lock");
        if !state.seen.insert(id.clone()) {
            return Ok(SendOutcome::Duplicate);
        }
        let queue = state.pending.entry(key.clone()).or_default();
        if queue.len() >= MAX_QUEUE_PER_RECIPIENT {
            state.seen.remove(&id);
            return Err(BusError::Storm(key, MAX_QUEUE_PER_RECIPIENT));
        }
        queue.push(message);
        if self.activated.lock().expect("bus lock").contains(&key) {
            Ok(SendOutcome::Delivered)
        } else {
            Ok(SendOutcome::QueuedUnactivated {
                warning: format!(
                    "recipient `{key}` not activated; queued, delivered on activation"
                ),
            })
        }
    }

    /// Drain a recipient's pending messages in send order.
    #[must_use]
    pub fn drain_for(&self, recipient: &PrimitiveId) -> Vec<PrimitiveMessage> {
        self.state
            .lock()
            .expect("bus lock")
            .pending
            .remove(&recipient.as_string())
            .unwrap_or_default()
    }

    /// Pending (undrained) count for a recipient.
    #[must_use]
    pub fn pending_count(&self, recipient: &PrimitiveId) -> usize {
        self.state
            .lock()
            .expect("bus lock")
            .pending
            .get(&recipient.as_string())
            .map_or(0, Vec::len)
    }

    /// Acknowledge receipt (read tracking).
    pub fn ack(&self, recipient: &PrimitiveId, id: &str) {
        let mut state = self.state.lock().expect("bus lock");
        state
            .acked
            .insert(format!("{}:{id}", recipient.as_string()));
        if let Some(queue) = state.pending.get_mut(&recipient.as_string()) {
            queue.retain(|message| message.id.0.to_string() != id);
        }
    }

    /// Whether `id` was acknowledged by `recipient`.
    #[must_use]
    pub fn is_acked(&self, recipient: &PrimitiveId, id: &str) -> bool {
        self.state
            .lock()
            .expect("bus lock")
            .acked
            .contains(&format!("{}:{id}", recipient.as_string()))
    }
}
