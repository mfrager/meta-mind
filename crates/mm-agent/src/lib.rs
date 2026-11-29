//! `mm-agent` — the Meta-Mind agent-loop contracts.
//!
//! This crate defines what an agent loop **is**: one complete, bounded run
//! that reasons, requests model output, invokes tools, and terminates. It
//! owns the [`AgentLoop`] trait, the run request/result types, the normalized
//! event vocabulary, run budgets, the implementation registry, and scripted
//! mocks for the contract suite.
//!
//! # Invariants
//!
//! - Every loop reaches the model through [`model::AgentModelStream`], an
//!   Agentstream-backed capability. There is no URL / API-key / client
//!   variant anywhere in this crate.
//! - Message and event types are Meta-Mind-owned. Loop-library types
//!   (yoagent or otherwise) live in adapter crates and are converted at the
//!   boundary.
//! - This crate depends on no loop library, no environment crate, no
//!   provider, and no global state.
//!
//! A model's stop finish reason ends the current assistant response; it does
//! **not** establish that the user's objective was achieved. Task completion
//! is decided by the run coordinator (Phase 4), never by the loop.

#![forbid(unsafe_code)]

pub mod capabilities;
pub mod config;
pub mod errors;
pub mod events;
pub mod ids;
pub mod mock;
pub mod model;
pub mod registry;
pub mod request;
pub mod result;
pub mod services;

pub use capabilities::{AgentLoopCapabilities, RequiredCapabilities};
pub use config::{AgentConfig, LoopTableConfig};
pub use errors::AgentLoopError;
pub use events::{AgentEvent, AgentEventKind, AgentEventSink};
pub use ids::{AgentLoopId, RunId};
pub use mock::{
    mock_services, MockArtifacts, MockContext, MockLoop, MockModel, MockPolicy, MockScript,
    MockToolExecutor,
};
pub use model::{AgentModelRequest, AgentModelResponse, AgentModelStream, ModelToolCall};
pub use registry::{AgentLoop, AgentLoopRegistry};
pub use request::{
    AgentMessage, AgentRole, AgentRunRequest, ContentBlock, ContextRefreshPolicy, EnvAttachment,
    EnvRetention, ModelHandle, ResolvedTool, ResolvedToolSet, RunLimits,
};
pub use result::{AgentRunResult, TerminationReason, ToolCallSummary};
pub use services::{
    AgentRunServices, ArtifactRef, ArtifactStore, ContextService, ContextUpdate, PolicyDecision,
    PolicyGate, ToolCall, ToolExecutor, ToolResult,
};
