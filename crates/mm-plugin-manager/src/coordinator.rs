//! `SectionCoordinator` — merge, choice, order for one power.
//!
//! Resolve picks sources. After that plain Rust calls serve hot paths.
//! The coordinator never sits in each call.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use mm_plugin_core::SectionId;

/// One exchange form between plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exchange {
    /// One typed call from peer to peer.
    Direct,
    /// One broadcast event, many readers.
    Event,
    /// Many writers touch one state face.
    Shared,
}

/// Coordinator for one section. Holds shared state and shared events.
#[derive(Debug)]
pub struct SectionCoordinator {
    section: SectionId,
    state: HashMap<String, serde_json::Value>,
    events: HashMap<String, Vec<String>>,
}

impl SectionCoordinator {
    #[must_use]
    pub fn new(section: SectionId) -> Self {
        Self {
            section,
            state: HashMap::new(),
            events: HashMap::new(),
        }
    }

    #[must_use]
    pub fn section(&self) -> &SectionId {
        &self.section
    }

    /// Write one shared state value.
    pub fn shared_set(&mut self, key: &str, value: serde_json::Value) {
        self.state.insert(key.into(), value);
    }

    /// Read one shared state value.
    #[must_use]
    pub fn shared_get(&self, key: &str) -> Option<&serde_json::Value> {
        self.state.get(key)
    }

    /// Post one event message to all readers.
    pub fn post(&mut self, event: &str, message: &str) {
        self.events.entry(event.into()).or_default().push(message.into());
    }

    /// Read all messages for one event.
    #[must_use]
    pub fn reads(&self, event: &str) -> Vec<String> {
        self.events.get(event).cloned().unwrap_or_default()
    }

    /// Pick the first live source. Used for routed or choice reads.
    #[must_use]
    pub fn choose_first<T: Clone>(sources: &[T]) -> Option<T> {
        sources.first().cloned()
    }

    /// Run pipeline steps in fixed order. Used for `Pipeline` merge.
    #[must_use]
    pub fn chain_run<T>(input: T, steps: Vec<Box<dyn Fn(T) -> T>>) -> T {
        let mut value = input;
        for step in steps {
            value = step(value);
        }
        value
    }

    /// Join many results to one list. Used for `Aggregator` merge.
    #[must_use]
    pub fn join<T: Clone>(sources: &[Vec<T>]) -> Vec<T> {
        let mut out = vec![];
        for list in sources {
            out.extend(list.iter().cloned());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_state_and_events_stay_in_section() {
        let mut c = SectionCoordinator::new(SectionId("memory".into()));
        c.shared_set("policy", serde_json::json!({"keep": 30}));
        assert_eq!(c.shared_get("policy").unwrap(), &serde_json::json!({"keep": 30}));
        c.post("data.changed", "memory.stored");
        c.post("data.changed", "memory.stored");
        assert_eq!(c.reads("data.changed").len(), 2);
    }

    #[test]
    fn chain_runs_in_fixed_order() {
        let out = SectionCoordinator::chain_run(1_i32, vec![
            Box::new(|v| v + 1),
            Box::new(|v| v * 10),
        ]);
        assert_eq!(out, 20);
    }

    #[test]
    fn join_merges_many_sources() {
        let out = SectionCoordinator::join(&[vec!["g"], vec!["v"]]);
        assert_eq!(out, vec!["g", "v"]);
        let one: Option<&str> = SectionCoordinator::choose_first(&["g", "v"]);
        assert_eq!(one, Some("g"));
    }
}
