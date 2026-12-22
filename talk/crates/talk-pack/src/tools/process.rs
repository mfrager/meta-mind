//! `ps` and `kill` process-monitor command entry points.
//!
//! These commands act on the shared task face, not on the model-facing tool
//! list. The VFS exposes the same task state read-only under `/process`.

use crate::error::TalkError;
use crate::runtime::TasksManage;

/// Execute one `ps` command through the task face.
pub fn execute_ps(
    tasks: &dyn TasksManage,
    arguments: &str,
    session_id: Option<&str>,
) -> Result<String, TalkError> {
    tasks.ps_report(arguments.trim(), session_id)
}

/// Execute one `kill` command through the task face.
pub fn execute_kill(
    tasks: &dyn TasksManage,
    arguments: &str,
    session_id: Option<&str>,
) -> Result<String, TalkError> {
    tasks.kill_command(arguments.trim(), session_id)
}
