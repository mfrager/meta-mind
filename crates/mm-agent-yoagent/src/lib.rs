//! `mm-agent-yoagent` — the Agentstream-backed yoagent agent loop.
//!
//! [`YoagentLoop`] implements [`mm_agent::AgentLoop`]
//! on yoagent 0.27.9's stateless [`agent_loop`](yoagent::agent_loop::agent_loop).
//! Every model call flows through [`mm_agentstream::LlmGateway`]: the
//! [`AgentstreamProvider`] translates the
//! loop's provider call into an Agentstream request and the Agentstream
//! stream back into the loop's events. There is no other model path.
//!
//! # Architectural rules enforced here
//!
//! - **Agentstream is the only model gateway.** The provider holds an
//!   `Arc<LlmGateway>` and nothing else — no provider registry, no
//!   `ModelConfig`, no raw HTTP client, no credentials. A bypass does not
//!   compile: there is no constructor that accepts anything else.
//! - **Retry belongs to Agentstream.** The loop runs with
//!   [`RetryConfig::none`](yoagent::retry::RetryConfig); yoagent emits no
//!   `ProviderRetry` on our path. Every attempt is journaled by the gateway.
//! - **Partial output from a failed attempt is never a result.** Provider
//!   errors return `Err`; the loop ends the turn with `StopReason::Error`
//!   and the gateway's `llm.error` record is the canonical account.
//!
//! # Disabled yoagent machinery (deliberate, documented)
//!
//! Stateful `Agent`, session/history, LLM compaction and auto-compaction,
//! built-in providers, prompt caching hints (left default; requests bypass
//! the semantic cache as `Purpose::Agent`), tool output sink, steering,
//! sub-agents, decision models, input filters, extensions, MCP, OpenAPI,
//! skills, GASP, structured-output schemas, `convert_to_llm` /
//! `transform_context` overrides, and parallel/batched tool execution (the
//! adapter forces `Sequential`; see `driver`).
//!
//! # Cancellation, budgets, recovery
//!
//! Cancellation propagates through the run token into provider streaming
//! and tool execution. Budgets are enforced at three layers: the run's
//! [`mm_agent::RunLimits`] seed yoagent's `ExecutionLimits`, Agentstream
//! enforces provider-level limits, and the coordinator (Phase 4) enforces
//! the run envelope. A cancelled run ends `Cancelled`; budget markers map to
//! the matching [`mm_agent::TerminationReason`].

#![forbid(unsafe_code)]

pub mod context_hook;
pub mod convert;
pub mod driver;
pub mod events;
pub mod provider;
pub mod tools;

pub use context_hook::MetaTurnHook;
pub use convert::{
    llm_response_to_yo, mm_agent_message_to_yo, parse_tool_arguments, provider_error_for_llm,
    stream_config_to_llm_request, yo_agent_message_to_mm, yo_message_to_llm,
};
pub use driver::{check_capabilities, YoagentLoop};
pub use events::{terminal_reason, DrainState};
pub use provider::AgentstreamProvider;
pub use tools::{MetaMiddleware, MetaTool, PolicyOutcome};
