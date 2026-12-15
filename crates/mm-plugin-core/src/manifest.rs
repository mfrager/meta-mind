//! IDs and manifest fields (design §3.2, §3.4, §3.11).

use serde::{Deserialize, Serialize};

/// Plugin id, e.g. `core`, `heelo`, `identity`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PluginId(pub String);

/// Section id, e.g. `memory`, `tools`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SectionId(pub String);

/// Resource contract id, e.g. `memory.recall`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResourceId(pub String);

/// Event id, e.g. `data.changed`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EventId(pub String);

/// Semver string, e.g. `1.0.0`. Kept as string in Phase 1.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Version(pub String);

/// One permission string, e.g. `environment.files:read`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Permission(pub String);

/// A resource the plugin needs or may use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRequirement {
    pub id: ResourceId,
}

/// A resource the plugin makes free for others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceDeclaration {
    pub id: ResourceId,
}

/// How the plugin touches a resource: read, write, invoke, subscribe, schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceUse {
    pub id: ResourceId,
    pub access: String,
}

/// Frontend parts linked to this plugin (design §3.11).
/// The UI mounts these only when the plugin bindings are live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FrontendBinding {
    /// e.g. `components/primitive/process-visualizer.tsx`.
    pub components: Vec<String>,
    /// e.g. `primitive.*`.
    pub events: Vec<String>,
    /// e.g. `/heelo`.
    pub routes: Vec<String>,
}
