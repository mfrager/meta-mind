//! `ps` and `kill` process-monitor command entry points.
//!
//! The canonical implementation lives in `tools::process`; this module keeps
//! the task-side path for existing callers.

pub use crate::tools::process::{execute_kill, execute_ps};
