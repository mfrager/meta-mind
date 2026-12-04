//! `mm-exec-session` — Phase 1 execution sessions (§14.6, §14.9–§14.12).
//!
//! One [`ExecutionSession`] per yoagent session: serialized commands,
//! workspace staging, meter, runtime pins, and cancellation. Restoring a
//! session restores workspace + meter + pins — never a live interpreter
//! (O17, RR4). Depends on the environment facade (which re-exports the
//! manager) plus the workspace — never on yoagent or bashkit directly.

#![forbid(unsafe_code)]

pub mod cancellation;
pub mod meter;
pub mod pins;
pub mod registry;
pub mod session;
pub mod transcript;
pub mod workspace;

pub use cancellation::{cancel_session, is_cancelled};
pub use meter::{render_meter, render_meter_footer, BudgetSnapshot, MeterSnapshot, SessionMeter};
pub use pins::RuntimePin;
pub use registry::ExecutionSessionRegistry;
pub use session::{ExecutionSession, SessionId};
pub use transcript::{
    deserialize_transcript, serialize_transcript, TranscriptBlock, TranscriptMessage,
};
pub use workspace::{init_workspace, WorkspaceLayout};
