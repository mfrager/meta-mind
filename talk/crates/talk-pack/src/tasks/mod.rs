//! Tasks: shared registry, process commands, shell scripts, and delegation.

pub mod persistence;
pub mod registry;
pub mod request;
pub mod request_file;
pub mod shell;
pub mod task;
pub mod commands;

pub use registry::{kill_command, ps_report, TaskRegistry};
pub use request::RequestTool;
pub use request_file::{parse_duration, parse_request_text, read_request_file, RequestSpec};
pub use shell::ShellRunner;
pub use task::{new_schedule_id, new_task_id, TaskRecord};
