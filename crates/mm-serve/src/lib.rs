//! `mm-serve` — the kept MetaMind server.
//!
//! One turn route, one append-only agentstream, one session list, and health.
//! Exactly one execution path: every turn runs through the coordinator.
//! Retired surfaces (controller, chat, three-pass pipeline, data, and
//! LLM-activity) are in `archive/legacy/`.

#![forbid(unsafe_code)]

pub mod dto;
pub mod error;
pub mod metrics;
pub mod middleware;
pub mod routes;
pub mod run_bridge;
pub mod services;
pub mod sse;
pub mod state;

pub use error::AppError;
pub use routes::router;
pub use state::AppState;
