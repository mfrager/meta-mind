//! Call leases. Unload waits for live calls to drain or cancels by rule.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

/// Counts live calls per plugin. Drop waits for zero or cancels.
#[derive(Debug, Default)]
pub struct LeaseTracker {
    live: HashMap<String, usize>,
    cancelled: HashSet<String>,
}

impl LeaseTracker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark one live call for `plugin`.
    pub fn acquire(&mut self, plugin: &str) {
        *self.live.entry(plugin.into()).or_default() += 1;
        self.cancelled.remove(plugin);
    }

    /// Mark one call done for `plugin`.
    pub fn release(&mut self, plugin: &str) {
        let n = self.live.get(plugin).copied().unwrap_or(0);
        if n <= 1 {
            self.live.remove(plugin);
        } else {
            self.live.insert(plugin.into(), n - 1);
        }
    }

    /// Live call count for `plugin`.
    #[must_use]
    pub fn pending(&self, plugin: &str) -> usize {
        self.live.get(plugin).copied().unwrap_or(0)
    }

    /// True when `plugin` was cancelled on unload.
    #[must_use]
    pub fn was_cancelled(&self, plugin: &str) -> bool {
        self.cancelled.contains(plugin)
    }

    /// Drain when quiet, else cancel. Always leaves zero live calls.
    pub fn drain_or_cancel(&mut self, plugin: &str) {
        if self.pending(plugin) > 0 {
            self.cancelled.insert(plugin.into());
        }
        self.live.remove(plugin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_clears_quiet_plugin() {
        let mut t = LeaseTracker::new();
        t.acquire("core-loop");
        t.release("core-loop");
        t.drain_or_cancel("core-loop");
        assert_eq!(t.pending("core-loop"), 0);
        assert!(!t.was_cancelled("core-loop"));
    }

    #[test]
    fn busy_unload_marks_cancel() {
        let mut t = LeaseTracker::new();
        t.acquire("heelo");
        t.drain_or_cancel("heelo");
        assert_eq!(t.pending("heelo"), 0);
        assert!(t.was_cancelled("heelo"));
    }
}
