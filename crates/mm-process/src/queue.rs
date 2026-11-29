//! Durable per-instance queues: FIFO with priority, leases, batches.
//!
//! The queue is persisted as JSON; the in-memory index here is the dequeue
//! path. Enqueue writes first (the store appends before this index mutates, so
//! a crash never loses an item), and a lease expiry requeues the item instead
//! of dropping it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ProcessError, Result};

/// The default per-instance depth cap.
pub const DEFAULT_QUEUE_DEPTH_CAP: usize = 1_000;
/// An item older than this wins over priority (starvation guard).
pub const DEFAULT_PRIORITY_AGE_MS: u64 = 60_000;

/// Queue item lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueItemState {
    /// Waiting for a lease.
    Queued,
    /// Leased to a worker.
    Processing,
    /// Finished.
    Done,
}

/// One unit of process work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    /// Item id (`<instance>/<ULID>`).
    pub id: String,
    /// Owning instance URI.
    pub instance_uri: String,
    /// Work payload.
    pub payload: Value,
    /// Dedupe key: a repeat enqueue returns the existing item.
    #[serde(default)]
    pub idempotency_key: Option<String>,
    /// Higher runs first; FIFO breaks ties.
    #[serde(default)]
    pub priority: i32,
    /// Creation time.
    pub created_at_ms: u64,
    /// Lifecycle state.
    pub state: QueueItemState,
    /// Lease owner while processing.
    #[serde(default)]
    pub owner: Option<String>,
    /// Lease deadline while processing.
    #[serde(default)]
    pub deadline_ms: u64,
    /// Lease count.
    #[serde(default)]
    pub attempts: u32,
}

impl QueueItem {
    /// Whether a processing lease has expired.
    pub fn lease_expired(&self, now_ms: u64) -> bool {
        self.state == QueueItemState::Processing && self.deadline_ms <= now_ms
    }
}

/// One instance's queue with its dequeue index.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceQueue {
    /// Every item ever enqueued (Done items are retained for audit).
    pub items: Vec<QueueItem>,
}

impl InstanceQueue {
    /// The number of unfinished items.
    pub fn depth(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.state != QueueItemState::Done)
            .count()
    }

    /// Enqueue, or return the existing item for a duplicate idempotency key.
    pub fn enqueue(&mut self, item: QueueItem, depth_cap: usize) -> Result<QueueItem> {
        if let Some(key) = item.idempotency_key.as_deref() {
            if !key.is_empty() {
                if let Some(existing) = self.items.iter().find(|existing| {
                    existing.instance_uri == item.instance_uri
                        && existing.idempotency_key.as_deref() == Some(key)
                        && existing.state != QueueItemState::Done
                }) {
                    return Ok(existing.clone());
                }
            }
        }
        if self.depth() >= depth_cap.max(1) {
            return Err(ProcessError::QueueFull(format!(
                "queue for {} is at its depth cap of {depth_cap}",
                item.instance_uri
            )));
        }
        self.items.push(item.clone());
        Ok(item)
    }

    /// Requeue expired leases. Returns the reclaimed count.
    pub fn requeue_expired(&mut self, now_ms: u64) -> usize {
        let mut reclaimed = 0;
        for item in &mut self.items {
            if item.lease_expired(now_ms) {
                item.state = QueueItemState::Queued;
                item.owner = None;
                item.deadline_ms = 0;
                reclaimed += 1;
            }
        }
        reclaimed
    }

    /// Lease the next item: expired leases first implicitly (call
    /// `requeue_expired` first), then the oldest item past the starvation age,
    /// else highest priority and oldest first.
    pub fn lease_next(
        &mut self,
        now_ms: u64,
        owner: &str,
        lease_ms: u64,
        priority_age_ms: u64,
    ) -> Option<QueueItem> {
        self.requeue_expired(now_ms);
        let oldest_queued_age = self
            .items
            .iter()
            .filter(|item| item.state == QueueItemState::Queued)
            .map(|item| now_ms.saturating_sub(item.created_at_ms))
            .max()
            .unwrap_or(0);
        let starved = oldest_queued_age >= priority_age_ms;
        let mut best: Option<usize> = None;
        for (index, item) in self.items.iter().enumerate() {
            if item.state != QueueItemState::Queued {
                continue;
            }
            let better = match best {
                None => true,
                Some(current) => {
                    let incumbent = &self.items[current];
                    if starved {
                        item.created_at_ms < incumbent.created_at_ms
                            || (item.created_at_ms == incumbent.created_at_ms
                                && item.id < incumbent.id)
                    } else if item.priority != incumbent.priority {
                        item.priority > incumbent.priority
                    } else if item.created_at_ms != incumbent.created_at_ms {
                        item.created_at_ms < incumbent.created_at_ms
                    } else {
                        item.id < incumbent.id
                    }
                }
            };
            if better {
                best = Some(index);
            }
        }
        best.map(|index| {
            let item = &mut self.items[index];
            item.state = QueueItemState::Processing;
            item.owner = Some(owner.into());
            item.deadline_ms = now_ms.saturating_add(lease_ms);
            item.attempts = item.attempts.saturating_add(1);
            item.clone()
        })
    }

    /// Lease up to `max` items, grouped by the first item's batch key when the
    /// payloads carry one.
    pub fn lease_batch(
        &mut self,
        now_ms: u64,
        owner: &str,
        lease_ms: u64,
        priority_age_ms: u64,
        max: usize,
    ) -> Vec<QueueItem> {
        let mut batch = Vec::new();
        let first = match self.lease_next(now_ms, owner, lease_ms, priority_age_ms) {
            Some(item) => item,
            None => return batch,
        };
        let key: Option<String> = first
            .payload
            .get("batch_key")
            .and_then(Value::as_str)
            .map(str::to_owned);
        batch.push(first);
        while batch.len() < max.max(1) {
            let next = self.lease_next(now_ms, owner, lease_ms, priority_age_ms);
            match next {
                Some(item) => {
                    let item_key: Option<String> = item
                        .payload
                        .get("batch_key")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    if key.is_some() && item_key != key {
                        // Wrong group: release this lease and stop the batch.
                        self.release(&item.id, owner);
                        break;
                    }
                    batch.push(item);
                }
                None => break,
            }
        }
        batch
    }

    /// Release a lease back to `Queued` without completing.
    pub fn release(&mut self, id: &str, owner: &str) -> bool {
        match self.items.iter_mut().find(|item| {
            item.id == id
                && item.state == QueueItemState::Processing
                && item.owner.as_deref() == Some(owner)
        }) {
            Some(item) => {
                item.state = QueueItemState::Queued;
                item.owner = None;
                item.deadline_ms = 0;
                true
            }
            None => false,
        }
    }

    /// Complete one leased item.
    pub fn complete(&mut self, id: &str, owner: &str) -> Result<()> {
        match self.items.iter_mut().find(|item| item.id == id) {
            Some(item) => {
                if item.state != QueueItemState::Processing || item.owner.as_deref() != Some(owner)
                {
                    return Err(ProcessError::Failed(format!(
                        "queue item `{id}` is not leased to this worker"
                    )));
                }
                item.state = QueueItemState::Done;
                item.owner = None;
                item.deadline_ms = 0;
                Ok(())
            }
            None => Err(ProcessError::NotFound(format!("queue item `{id}`"))),
        }
    }

    /// The oldest unfinished item age, for backpressure telemetry.
    pub fn oldest_age_ms(&self, now_ms: u64) -> u64 {
        self.items
            .iter()
            .filter(|item| item.state != QueueItemState::Done)
            .map(|item| now_ms.saturating_sub(item.created_at_ms))
            .max()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(id: &str, key: Option<&str>, priority: i32, at: u64) -> QueueItem {
        QueueItem {
            id: id.into(),
            instance_uri: "mmd:process/T/I".into(),
            payload: json!({}),
            idempotency_key: key.map(str::to_owned),
            priority,
            created_at_ms: at,
            state: QueueItemState::Queued,
            owner: None,
            deadline_ms: 0,
            attempts: 0,
        }
    }

    #[test]
    fn duplicates_return_the_existing_item() {
        let mut queue = InstanceQueue::default();
        queue.enqueue(item("a", Some("k"), 0, 1), 10).unwrap();
        let duplicate = queue.enqueue(item("b", Some("k"), 9, 2), 10).unwrap();
        assert_eq!(duplicate.id, "a");
        assert_eq!(queue.depth(), 1);
    }

    #[test]
    fn depth_cap_rejects_with_queue_full() {
        let mut queue = InstanceQueue::default();
        queue.enqueue(item("a", None, 0, 1), 1).unwrap();
        let error = queue.enqueue(item("b", None, 0, 2), 1).unwrap_err();
        assert_eq!(error.code(), "QUEUE_FULL");
    }

    #[test]
    fn priority_orders_dequeue_then_fifo() {
        let mut queue = InstanceQueue::default();
        queue.enqueue(item("low", None, 0, 1), 10).unwrap();
        queue.enqueue(item("high", None, 5, 2), 10).unwrap();
        queue.enqueue(item("mid", None, 5, 3), 10).unwrap();
        let first = queue.lease_next(10, "w", 100, 60_000).unwrap();
        let second = queue.lease_next(10, "w", 100, 60_000).unwrap();
        assert_eq!(first.id, "high");
        assert_eq!(second.id, "mid");
    }

    #[test]
    fn starvation_promotes_an_old_item() {
        let mut queue = InstanceQueue::default();
        queue.enqueue(item("old", None, 0, 1), 10).unwrap();
        queue.enqueue(item("new", None, 9, 1_000), 10).unwrap();
        let first = queue
            .lease_next(100_000, "w", 100, DEFAULT_PRIORITY_AGE_MS)
            .unwrap();
        assert_eq!(first.id, "old");
    }

    #[test]
    fn expired_leases_requeue_and_complete_needs_the_owner() {
        let mut queue = InstanceQueue::default();
        queue.enqueue(item("a", None, 0, 1), 10).unwrap();
        let leased = queue.lease_next(10, "w1", 50, 60_000).unwrap();
        assert!(queue.complete(&leased.id, "w2").is_err());
        assert_eq!(queue.requeue_expired(100), 1);
        let leased = queue.lease_next(100, "w2", 50, 60_000).unwrap();
        assert_eq!(leased.attempts, 2);
        assert!(queue.complete(&leased.id, "w2").is_ok());
        assert_eq!(queue.depth(), 0);
    }

    #[test]
    fn batches_group_by_key() {
        let mut queue = InstanceQueue::default();
        for (id, key) in [("a", "x"), ("b", "x"), ("c", "y")] {
            let mut queued = item(id, None, 0, 1);
            queued.payload = json!({ "batch_key": key });
            queue.enqueue(queued, 10).unwrap();
        }
        let batch = queue.lease_batch(10, "w", 100, 60_000, 10);
        assert_eq!(batch.len(), 2);
        assert!(batch.iter().all(|item| item.payload["batch_key"] == "x"));
    }
}
