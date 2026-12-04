//! `mm-navigation-frame` — Phase 9 NavigationFrame (§4 P9).
//!
//! Search cost follows unresolved needs, not corpus size. A deterministic
//! partition fixes a map of bounded territories for the query's lifetime;
//! routing reads only [`WorkerCard`]s; a revising [`NeedGraph`] records what
//! the query still needs and in what order; one worker is called per step; a
//! three-valued assessment turns each [`WorkerReport`] into
//! resolved/partial/unresolved; and recovery moves a stalled need through
//! reframe, reroute, and fallback within `rho` routings. Synthesis emits only
//! evidence-backed claims and refuses the rest.
//!
//! ```text
//! space ─▶ partition ─▶ TerritoryMap + WorkerCards (fixed for the query)
//!                             │
//! query ─▶ NeedGraph G_t ─▶ select need ─▶ stage-1 rank ─▶ stage-2 decide
//!              ▲                                              │
//!              │                                              ▼
//!        update (resolved/partial) ◀── assess ◀── one worker.search(need)
//!              │                       │
//!              │                    stall? ─▶ reframe / reroute / fallback
//!              ▼
//!        synthesizer ─▶ claims + support matrix, or refusal
//! ```

#![forbid(unsafe_code)]

pub mod card;
pub mod config;
pub mod coordinator;
pub mod index;
pub mod judge;
pub mod need;
pub mod rdf;
pub mod recovery;
pub mod router;
pub mod space;
pub mod synthesis;
pub mod telemetry;
pub mod text;
pub mod verify;
pub mod worker;

pub use card::WorkerCard;
pub use config::NavConfig;
pub use coordinator::{
    DemandRecord, NavError, NeedDrivenSearchCoordinator, RunReport, SearchRequest,
};
pub use index::{
    index_runtime, load_dump, parse_dump, run_index, stage_space, write_script, IndexArtifact,
    IndexDump, IndexError, IndexRun, WorkspaceFs, ARTIFACT_PATH, INDEX_SCRIPT, SCRIPT_PATH,
    SPACE_DIR,
};
pub use judge::{
    conflicts, Assessment, EvidenceConflict, LexicalResolutionJudge, ResolutionJudge, ScriptedJudge,
};
pub use need::{
    decompose, Attempt, InformationNeed, InitialNeed, NeedChange, NeedError, NeedGraph, NeedOrigin,
    NeedUpdate, Resolution,
};
pub use rdf::{
    activation_iri, activation_quads, evidence_iri, need_graph_iri, need_iri, need_quads,
    q10_demand_audit, q11_open_needs, task_graph, territory_iri, territory_quads, worker_iri,
    DemandAudit, StoredNeed,
};
pub use recovery::{reframe, RecoveryAction, RecoveryPlan, RecoveryPolicy, StallDetector};
pub use router::{
    route, Candidate, HeuristicDecider, RouteChoice, RouteDecider, RouteDecision, ScriptedDecider,
    Stage1Router,
};
pub use space::{
    group_key, partition, ItemKind, Space, SpaceError, SpaceItem, Territory, TerritoryMap,
};
pub use synthesis::{OpenNeed, RefusedClaim, SupportRow, SynthesisReport, Synthesizer};
pub use telemetry::{NavEvent, Telemetry};
pub use text::{content_set, content_words, coverage, hash_text, overlap};
pub use verify::{verify_navigation, NavigationVerification};
pub use worker::{
    evidence, EvidenceUnit, FallbackSearch, LocalFallback, LocalTerritoryWorker, NavigationWorker,
    Provenance, ScriptedFallback, ScriptedWorker, SuggestedNeed, WorkerError, WorkerReport,
    WorkerRequest, WorkerSet,
};
