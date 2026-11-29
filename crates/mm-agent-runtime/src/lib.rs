//! `mm-agent-runtime` — the run coordinator.
//!
//! The coordinator is the only component that knows both sides: it resolves
//! a loop ([`AgentLoop`]) and an environment ([`EnvironmentManager`]) from
//! registries, builds the run-scoped tool set and system prompt, hands the
//! loop an [`AgentRunServices`] bundle, enforces the wall-clock budget,
//! drains the normalized event stream, runs deterministic completion checks,
//! and settles the environment per its retention policy.
//!
//! # What the coordinator never touches
//!
//! - No `yoagent` / `bashkit` types: backends arrive as trait objects through
//!   [`AgentLoopRegistry`] and [`EnvironmentRegistry`]. A test asserts this
//!   (`no_concrete_backend_types_in_source`).
//! - No model calls in completion: [`completion`] only runs injected
//!   [`CompletionCheck`] hooks — deterministic code, never a hidden model
//!   pass (a test asserts no `LlmClient` / `AgentModelStream` usage there).
//! - No second history DB: conversation history stays in the run request;
//!   the event log is the correlated trace, not a store.
//!
//! # Budgets at three layers
//!
//! The coordinator enforces wall-clock ([`budgets`]) and passes
//! token/iteration/tool-call limits through ([`RunLimits`]); Agentstream and
//! the environment enforce their own layers. A session-exhausted environment
//! ends the run ([`AgentLoopError::BudgetExhausted`]), because no further
//! tool call can succeed — per-call failures stay model-visible instead.
//!
//! # Sequential default
//!
//! Resolution always requires `parallel_tools: false` unless the run
//! explicitly opts in: the loop's default must never set Meta-Mind
//! concurrency policy. (v1 tools are all `SequentialOnly` anyway.)
//!
//! [`AgentLoop`]: mm_agent::AgentLoop
//! [`EnvironmentManager`]: mm_runtime_environment::EnvironmentManager
//! [`AgentRunServices`]: mm_agent::AgentRunServices
//! [`AgentLoopRegistry`]: mm_agent::AgentLoopRegistry
//! [`EnvironmentRegistry`]: resolve::EnvironmentRegistry
//! [`RunLimits`]: mm_agent::RunLimits
//! [`AgentLoopError::BudgetExhausted`]: mm_agent::AgentLoopError::BudgetExhausted
//! [`budgets`]: budgets
//! [`completion`]: completion
//! [`CompletionCheck`]: completion::CompletionCheck

pub mod budgets;
pub mod completion;
pub mod coordinator;
pub mod errors;
pub mod events;
pub mod observability;
pub mod prompt_ctx;
pub mod resolve;
pub mod spec;
pub mod tool_exec;
pub mod tools_registry;

pub use completion::CompletionCheck;
pub use coordinator::{RunCoordinator, RunOutcome};
pub use errors::CoordinatorError;
pub use observability::RunRecord;
pub use spec::{EnvSelection, LoopSelection, RunSpec};
pub use tool_exec::CoordinatorToolExecutor;
