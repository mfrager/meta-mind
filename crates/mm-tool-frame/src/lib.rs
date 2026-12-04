//! `mm-tool-frame` — Phase 3 ToolFrame: the first resident-competence path.
//!
//! The caller states a need; the frame grounds typed arguments against its
//! own schema, validates, invokes, and returns a structured result with
//! provenance. Every HEELO mechanism here is a service the model may use —
//! never a mandatory pipeline (O12). Depends on core/registry/discovery;
//! never on another family crate, never on the provider.

#![forbid(unsafe_code)]

pub mod executor;
pub mod gate;
pub mod orchestrator;
pub mod rdf;
pub mod resolver;
pub mod schema;
pub mod session;
pub mod units;
pub mod validate;

pub use executor::{
    Executor, ExecutorError, FakeRoute, FakeToolServer, HttpExecutor, McpExecutor, NativeExecutor,
    ProcessExecutor, ToolResponse,
};
pub use gate::{GateError, GatedArgs};
pub use orchestrator::{OrchestratorError, PlanStep, ToolRequestOrchestrator};
pub use resolver::{ProposedArg, ProvenanceKind, ResolverPrompt};
pub use schema::{
    ParamSpec, ParamType, SideEffects, ToolFaceError, ToolImplementation, ToolResource, ToolSchema,
};
pub use session::{SessionId as ToolSessionId, SessionStore};
pub use validate::{CriterionResult, ValidationReport};
