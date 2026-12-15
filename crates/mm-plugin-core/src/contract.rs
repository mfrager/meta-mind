//! Resource contracts and merge modes (design §3.5).

use serde::{Deserialize, Serialize};

use crate::manifest::ResourceId;

/// How a caller may touch a resource face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccessMode {
    Read,
    Write,
    Invoke,
    Subscribe,
    Schedule,
}

/// How many sources may serve one contract (design §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeMode {
    Exclusive,
    MultiProvider,
    Pipeline,
    Broadcast,
    SharedState,
    Aggregator,
}

/// How long a binding lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Process,
    Persistent,
    Session,
    Dynamic,
}

/// One typed face with one access rule (design §3.7).
/// Many sources can serve it under `merge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceContract {
    pub id: ResourceId,
    pub version: crate::manifest::Version,
    /// Face name for docs only. Hot paths use typed getters, not this string.
    pub face: String,
    pub access: Vec<AccessMode>,
    pub merge: MergeMode,
    pub scope: Scope,
}
