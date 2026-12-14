//! In-process directed-message bus (O5).
//!
//! Send is verbatim: the exact [`PrimitiveMessage`] is queued for the
//! recipient, never rewritten. A message to a not-yet-activated primitive
//! is queued with a warning and delivered on activation within the round.
//! Queues are bounded (message-storm guard); ids dedupe.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use mm_primitive_core::{NodeId, PrimitiveId, PrimitiveMessage};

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
    /// Targeted per-node queues: `(recipient primitive, recipient node)`.
    /// Phase 2 (finding 5): the scheduler addresses mail to consumer *nodes*,
    /// so two nodes sharing one primitive never race for one queue.
    node_pending: HashMap<(String, String), Vec<PrimitiveMessage>>,
    /// Seen ids per delivery queue (`queue-key:message-id`): the same id
    /// fanned out to two different recipients is two deliveries, not a
    /// duplicate; the same id twice to one queue still dedupes.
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
        self.enqueue(key, None, message)
    }

    /// Send one message to a specific consumer *node* (Phase 2: node-keyed
    /// delivery). Same verbatim/dedupe/storm rules as [`MessageBus::send`],
    /// scoped to the `(primitive, node)` queue. Retrieve with
    /// [`MessageBus::drain_for_node`].
    pub fn send_to_node(
        &self,
        message: PrimitiveMessage,
        node: &NodeId,
    ) -> Result<SendOutcome, BusError> {
        let key = message.to.as_string();
        let node_key = node.0.to_string();
        self.enqueue(key, Some(node_key), message)
    }

    fn enqueue(
        &self,
        recipient: String,
        node: Option<String>,
        message: PrimitiveMessage,
    ) -> Result<SendOutcome, BusError> {
        let queue_key = match &node {
            Some(node_key) => format!("{recipient}\0{node_key}"),
            None => recipient.clone(),
        };
        let id = message.id.0.to_string();
        let seen_key = format!("{queue_key}:{id}");
        let mut state = self.state.lock().expect("bus lock");
        if !state.seen.insert(seen_key.clone()) {
            return Ok(SendOutcome::Duplicate);
        }
        // Route into the targeted or the legacy queue.
        let queue_len = match &node {
            Some(node_key) => state
                .node_pending
                .entry((recipient.clone(), node_key.clone()))
                .or_default()
                .len(),
            None => state.pending.entry(recipient.clone()).or_default().len(),
        };
        if queue_len >= MAX_QUEUE_PER_RECIPIENT {
            state.seen.remove(&seen_key);
            return Err(BusError::Storm(recipient, MAX_QUEUE_PER_RECIPIENT));
        }
        match &node {
            Some(node_key) => state
                .node_pending
                .get_mut(&(recipient.clone(), node_key.clone()))
                .expect("targeted queue")
                .push(message),
            None => state
                .pending
                .get_mut(&recipient)
                .expect("recipient queue")
                .push(message),
        }
        if self
            .activated
            .lock()
            .expect("bus lock")
            .contains(&recipient)
        {
            Ok(SendOutcome::Delivered)
        } else {
            Ok(SendOutcome::QueuedUnactivated {
                warning: format!(
                    "recipient `{recipient}` not activated; queued, delivered on activation"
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

    /// Drain one node's mail (Phase 2: `same_primitive_two_nodes` /
    /// `delayed_delivery`). Takes the node's targeted queue whole (it was
    /// addressed to this node), plus legacy primitive-keyed mail whose
    /// correlation is a broadcast (`None`) or names one of
    /// `allowed_correlations` (the node's incoming senders). Anything else
    /// stays queued in order for its own recipient — two nodes sharing one
    /// primitive no longer race, and mail for an unscheduled primitive is
    /// never re-attributed as another node's inbound.
    #[must_use]
    pub fn drain_for_node(
        &self,
        recipient: &PrimitiveId,
        node: &NodeId,
        allowed_correlations: &[NodeId],
    ) -> Vec<PrimitiveMessage> {
        let mut state = self.state.lock().expect("bus lock");
        let mut taken = state
            .node_pending
            .remove(&(recipient.as_string(), node.0.to_string()))
            .unwrap_or_default();
        if let Some(queue) = state.pending.get_mut(&recipient.as_string()) {
            let mut kept = Vec::with_capacity(queue.len());
            for message in queue.drain(..) {
                let wanted = match message.correlation {
                    None => true,
                    Some(sender) => allowed_correlations.contains(&sender),
                };
                if wanted {
                    taken.push(message);
                } else {
                    kept.push(message);
                }
            }
            *queue = kept;
        }
        taken
    }

    /// Drop legacy-queued mail older than the previous round (Phase 2:
    /// `delayed_delivery` backstop). Mail sent in round `r` is consumable in
    /// `r` and `r + 1`; anything with `round + 1 < current_round` can only
    /// surface as stale inbound, so it is dropped. Returns the count.
    /// Targeted per-node queues are left alone: they are addressed, and the
    /// scheduler dead-letters them at send time when the node is finished.
    pub fn drop_stale_for(&self, recipient: &PrimitiveId, current_round: u32) -> usize {
        let mut state = self.state.lock().expect("bus lock");
        let Some(queue) = state.pending.get_mut(&recipient.as_string()) else {
            return 0;
        };
        let before = queue.len();
        queue.retain(|message| message.round + 1 >= current_round);
        before - queue.len()
    }

    /// Pending (undrained) count for a recipient (legacy queue).
    #[must_use]
    pub fn pending_count(&self, recipient: &PrimitiveId) -> usize {
        self.state
            .lock()
            .expect("bus lock")
            .pending
            .get(&recipient.as_string())
            .map_or(0, Vec::len)
    }

    /// Pending count in one node's targeted queue.
    #[must_use]
    pub fn pending_count_for_node(&self, recipient: &PrimitiveId, node: &NodeId) -> usize {
        self.state
            .lock()
            .expect("bus lock")
            .node_pending
            .get(&(recipient.as_string(), node.0.to_string()))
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
