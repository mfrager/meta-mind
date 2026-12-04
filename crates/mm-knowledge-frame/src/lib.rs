//! `mm-knowledge-frame` — Phase 8 KnowledgeFrame (§4 P8).
//!
//! One authoritative source gains a persistent, revisable, cited model that
//! carries reusable understanding into many tasks while the source stays the
//! authority for facts. `Construct` partitions and cites, `SelfLearn`
//! deepens and connects without task signals, `TaskLearn` revises only the
//! regions implicated by failed guidance tasks (never memorizing answers),
//! and every revision commits through the grounding and preservation gates
//! (O4) on the only publication path (O10). Activation returns structure
//! plus direct evidence inside a 24,000-token budget; stale sources and stale
//! representation policies refuse instead of silently falling back.
//!
//! ```text
//! corpus ─▶ SourceIndex ─▶ ConstructJob ─▶ SourceModel (draft)
//!                                            ├─ SelfLearn ─┐
//!                                            ├─ TaskLearn ─┤
//!                                            ▼             ▼
//!                                    grounding + preservation gates
//!                                            │
//!                                    commit_revision (publish)
//!                                            ▼
//!                              ActivationService ─▶ Solver (claims + citations)
//! ```

#![forbid(unsafe_code)]

pub mod activation;
pub mod answer;
pub mod audit;
pub mod config;
pub mod extract;
pub mod gate;
pub mod ingest;
pub mod learn;
pub mod model;
pub mod policy;
pub mod rdf;
pub mod source;
pub mod telemetry;
pub mod unit;

pub use activation::{
    ActivatedKnowledge, ActivationError, ActivationMode, ActivationService, ModelFragment,
    SourceEvidence,
};
pub use answer::{
    covers, score_answer, Claim, ClaimSupport, KnowledgeAnswer, RefusedClaim, Solver, SupportKind,
};
pub use audit::{audit, audit_from_quads, AuditFinding, SupportAudit};
pub use config::KnowledgeConfig;
pub use extract::{classify, split_sentences, Extractor};
pub use gate::{
    commit_revision, unit_tokens, CommitError, CommitReport, Entailment, EntailmentJudge,
    GroundingGate, GroundingRejection, GroundingReport, LexicalJudge, LostMeaning,
    PreservationGate, PreservationReport, RejectedUnit, ScriptedJudge,
};
pub use ingest::{
    ExtractionArtifact, ExtractionRun, IngestError, ARTIFACT_PATH, EXTRACTION_SCRIPT, SCRIPT_PATH,
};
pub use learn::{
    construct, coverage_gaps, evaluate_guidance, is_memorized, self_learn, task_learn,
    ConstructJob, ConstructReport, CoverageGap, GapKind, GuidanceResult, GuidanceTask,
    SelfLearnReport, TaskLearnReport,
};
pub use model::{CommitRecord, Entity, Extraction, ModelRelation, SourceModel, StageRecord};
pub use policy::{
    recalibrate_policy, PolicyDelta, PolicyError, PolicyGranularity, PolicyStore,
    RepresentationPolicy,
};
pub use rdf::{claim_quads, model_quads, q7_citation_chain, q7_unsupported_units, structure_quads};
pub use source::{
    estimate_tokens, ContentHash, DocMeta, Region, SourceCorpus, SourceDoc, SourceError,
    SourceIndex, Span,
};
pub use telemetry::{KnowledgeEvent, Telemetry};
pub use unit::{
    content_set, content_words, overlap, validate_unit, validate_units, Citation, SemanticUnit,
    UnitError, UnitKind, UnitOrigin, UnitRelation,
};
