//! Shell tool runner: `.sh` scripts through the embedded safe interpreter.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::error::TalkError;
use crate::runtime::{EnvironmentFiles, TaskId, TaskKind, TaskSummary, ToolsExecute};
use crate::tasks::registry::TaskRegistry;
use crate::tasks::request_file::read_script_file;
use crate::tools::bash::{check_shell_syntax, tokenize, BashTools};

const TRUNCATION_MARKER: &str = "\n[output truncated]";
const FORBIDDEN_SCRIPT_COMMANDS: &[&str] = &["data", "request", "sched"];

/// Runs `.sh` script targets with snapshot content, timeout, cancellation, and
/// bounded output capture.
pub struct ShellRunner {
    files: Arc<dyn EnvironmentFiles>,
    bash: Arc<BashTools>,
    tasks: Arc<TaskRegistry>,
    output_limit: usize,
    timeout: Duration,
}

impl ShellRunner {
    #[must_use]
    pub fn new(
        files: Arc<dyn EnvironmentFiles>,
        bash: Arc<BashTools>,
        tasks: Arc<TaskRegistry>,
        output_limit: usize,
        timeout: Duration,
    ) -> Self {
        Self {
            files,
            bash,
            tasks,
            output_limit: output_limit.max(1),
            timeout,
        }
    }

    /// Create a `Shell` task and run one script path. Script errors are
    /// recorded on the task and returned as a failed task summary.
    pub fn run_script(
        &self,
        path: &str,
        session_id: Option<&str>,
        parent_id: Option<&TaskId>,
    ) -> Result<TaskId, TalkError> {
        let id = self.tasks.create_full(
            TaskKind::Shell,
            path,
            session_id,
            parent_id,
            None,
            None,
            false,
        )?;
        self.run_with_task(&id, path)?;
        Ok(id)
    }

    /// Run one script for an existing task ID (used by the scheduler).
    pub fn run_with_task(&self, task_id: &TaskId, path: &str) -> Result<TaskSummary, TalkError> {
        let _ = self.tasks.start(task_id);
        let deadline = Instant::now() + self.timeout;
        let script = match read_script_file(&self.files, path) {
            Ok(text) => text,
            Err(error) => {
                let _ = self.tasks.fail(task_id, "script_invalid", &error);
                return self.task_summary(task_id);
            }
        };
        let mut output = String::new();
        let mut truncated = false;
        let mut failed: Option<(String, String)> = None;
        for raw_line in script.lines() {
            if self.tasks.is_cancelled(task_id) {
                return self.task_summary(task_id);
            }
            if Instant::now() >= deadline {
                failed = Some(("timeout".into(), "shell task deadline expired".into()));
                break;
            }
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if check_shell_syntax(line).is_err() {
                failed = Some((
                    "script_failed".into(),
                    check_shell_syntax(line).expect_err("checked above"),
                ));
                break;
            }
            let tokens = match tokenize(line) {
                Ok(tokens) => tokens,
                Err(error) => {
                    failed = Some(("script_failed".into(), error));
                    break;
                }
            };
            let Some(name) = tokens.first() else {
                continue;
            };
            if FORBIDDEN_SCRIPT_COMMANDS.contains(&name.as_str()) {
                failed = Some((
                    "script_failed".into(),
                    format!("denied: `{name}` is not allowed inside a script"),
                ));
                break;
            }
            if name == "kill" && tokens.iter().any(|token| token == "--all") {
                failed = Some((
                    "script_failed".into(),
                    "denied: `kill --all` is not allowed inside a script".into(),
                ));
                break;
            }
            let line_output: String;
            if name == "echo" {
                line_output = if tokens.len() > 1 {
                    format!("{}\n", tokens[1..].join(" "))
                } else {
                    "\n".into()
                };
            } else if name == "kill" {
                let rest = line.trim_start_matches("kill").trim();
                match crate::tasks::registry::kill_command(self.tasks.as_ref(), rest, None) {
                    Ok(text) => line_output = text,
                    Err(error) => {
                        failed = Some(("script_failed".into(), error.to_string()));
                        break;
                    }
                }
            } else {
                let arguments = serde_json::json!({"command": line}).to_string();
                let result = self.bash.execute("bash", &arguments, Some(deadline));
                if !result.ok {
                    failed = Some(("script_failed".into(), result.error));
                    break;
                }
                line_output = result.stdout;
            }
            if append_bounded(&mut output, &line_output, self.output_limit) {
                truncated = true;
                break;
            }
        }
        if failed.is_none() && self.tasks.is_cancelled(task_id) {
            return self.task_summary(task_id);
        }
        if truncated && !output.ends_with(TRUNCATION_MARKER) {
            output.push_str(TRUNCATION_MARKER);
        }
        if let Some((code, message)) = failed {
            let _ = self.tasks.fail(task_id, &code, &message);
        } else {
            let _ = self.tasks.complete(task_id, &output);
        }
        self.task_summary(task_id)
    }

    fn task_summary(&self, task_id: &TaskId) -> Result<TaskSummary, TalkError> {
        self.tasks
            .get(task_id)?
            .ok_or_else(|| TalkError::NotFound(format!("task {task_id}")))
    }
}

/// Append text up to `limit`. Returns true when the cap is reached.
fn append_bounded(output: &mut String, text: &str, limit: usize) -> bool {
    if output.len() >= limit {
        return true;
    }
    let marker_len = TRUNCATION_MARKER.len();
    let keep = limit.saturating_sub(marker_len);
    let remaining = limit - output.len();
    if text.len() <= remaining {
        output.push_str(text);
        return output.len() >= limit;
    }
    let target = if keep > output.len() {
        keep
    } else {
        limit
    };
    let though = if target > output.len() {
        target
    } else {
        limit.saturating_sub(marker_len)
    };
    let allowed = though.saturating_sub(output.len());
    let mut end = allowed.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    output.push_str(&text[..end]);
    true
}
