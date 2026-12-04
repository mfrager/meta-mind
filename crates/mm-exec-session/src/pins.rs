//! Runtime pins (`state.json`): first command pins resolved runtime+version
//! so a mid-task deploy cannot change semantics under a running script.

/// Pinned resolution for one language.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimePin {
    /// Language (`python`, `node`, ...).
    pub language: String,
    /// Resolved runtime id.
    pub runtime: String,
    /// Backend version string.
    pub version: String,
    /// Environment id, when one was pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}
