//! Being inspector wire types (Phase 2).
//!
//! `BeingStatus` is a per-session projection; `GraphExport` is the global
//! main-graph snapshot. Both are `ts-rs` shapes exported to
//! `frontend/src/lib/wire/being.ts` (hand-checked-in to match).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Compact per-session Being status (§1.1 of the inspector plan).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct BeingStatus {
    /// Owning session.
    pub session_id: String,
    /// Per-session monotonic revision.
    pub revision: u64,
    /// Epoch milliseconds.
    pub at: u64,
    /// Configured Being name.
    pub being: BeingName,
    /// Live topic label (`None` renders `<None>`).
    pub topic: Option<String>,
    /// Turn lifecycle hint.
    pub turn: TurnState,
    /// Run lifecycle hint.
    pub run: RunState,
    /// Graph seed + quad totals.
    pub graph: GraphStatus,
    /// Memory graph quads.
    pub memory: Counted,
    /// Goals graph quads.
    pub goals: Counted,
    /// Plugin registry counts.
    pub plugins: PluginStatus,
    /// Last agentstream seq observed for this session.
    pub last_seq: u64,
    /// Graph write revision embedded for the polling fallback.
    pub graph_rev: u64,
}

/// The Being name block.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct BeingName {
    /// Configured Being name.
    pub name: String,
}

/// Turn state hint.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct TurnState {
    /// `idle` | `running`.
    pub state: String,
    /// Owning turn when running.
    pub turn_id: Option<String>,
}

/// Run state hint.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct RunState {
    /// `idle` | `running`.
    pub state: String,
}

/// Graph seed + totals.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct GraphStatus {
    /// Whether the Being seed is present.
    pub seeded: bool,
    /// Total quads across all graphs.
    pub quads: usize,
    /// Per-graph quad counts.
    pub per_graph: std::collections::HashMap<String, usize>,
}

/// A single quad count.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct Counted {
    /// Quad count.
    pub quads: usize,
}

/// Plugin registry counts.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct PluginStatus {
    /// Active modules.
    pub active: usize,
    /// Known modules.
    pub known: usize,
    /// Plugin ABI version.
    pub abi_version: u32,
}

/// Main-graph RDF/XML snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct GraphExport {
    /// Graph write revision.
    pub rev: u64,
    /// Epoch milliseconds.
    pub at: u64,
    /// The `rdf:RDF` document.
    pub xml: String,
    /// True when the cap cut the document.
    pub truncated: bool,
    /// Byte length of `xml`.
    pub bytes: usize,
    /// `Some(iri)` for a per-graph triple export, `None` for the union.
    #[serde(default)]
    pub graph: Option<String>,
}

/// One entry of `GET /api/graph/list`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct GraphListEntry {
    /// Graph IRI (`urn:mm:graph:*`).
    pub graph: String,
    /// Quad count.
    pub quads: usize,
}

/// Named-graph inventory for the inspector graph picker.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "being.ts")]
pub struct GraphList {
    /// Graph write revision.
    pub rev: u64,
    /// Per-graph counts in backend order (empty graphs omitted).
    pub graphs: Vec<GraphListEntry>,
}
