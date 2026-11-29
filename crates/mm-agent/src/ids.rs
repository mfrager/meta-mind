//! Stable identifiers for agent loops and runs.
//!
//! [`AgentLoopId`] names a registered loop implementation (`"yoagent"`,
//! `"native"`, ...). [`RunId`] names one bounded agent run. Session and turn
//! identity continue to come from `mm_core::{SessionId, TurnId}`.

use serde::{Deserialize, Serialize};
use std::fmt;

/// A registered agent-loop implementation id (e.g. `"yoagent"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AgentLoopId(String);

impl AgentLoopId {
    /// Wrap an existing implementation id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The string form.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AgentLoopId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for AgentLoopId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for AgentLoopId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// One bounded agent run. Unique across the system.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RunId(String);

impl RunId {
    /// Wrap an existing run id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// A fresh lowercase ULID run id.
    pub fn generate() -> Self {
        Self(mm_core::id::UlidFactory::new().next_string())
    }

    /// The string form.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for RunId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for RunId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_json_as_plain_strings() {
        let loop_id = AgentLoopId::new("yoagent");
        let run_id = RunId::new("01j0000000000000000000000");
        assert_eq!(
            serde_json::to_value(&loop_id).unwrap(),
            serde_json::Value::String("yoagent".into())
        );
        assert_eq!(
            serde_json::from_value::<RunId>(serde_json::Value::String(
                "01j0000000000000000000000".into()
            ))
            .unwrap(),
            run_id
        );
    }

    #[test]
    fn generated_run_ids_are_unique_and_lowercase() {
        let a = RunId::generate();
        let b = RunId::generate();
        assert_ne!(a, b);
        assert_eq!(a.as_str().to_ascii_lowercase(), a.as_str());
        assert_eq!(a.as_str().len(), mm_core::id::ULID_LEN);
    }
}
