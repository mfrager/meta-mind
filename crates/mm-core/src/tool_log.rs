//! Per-tool internal log buffer.
//!
//! Tools write human-oriented diagnostics here via [`ToolLog::log`]. The
//! router stores the joined string on [`mm_agent::ToolResult::log`] (via the
//! substrate bridge) so it lands in the agentstream `run.tool_result`
//! `detail.log` attribute and renders as its own UI box. The model-visible
//! `output` is untouched: the log is observability, not prompt content.

/// Append-only line buffer owned by one tool call.
#[derive(Debug, Default, Clone)]
pub struct ToolLog {
    lines: Vec<String>,
}

impl ToolLog {
    /// Empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Push one line. Empty lines are kept as-is; callers should keep lines short.
    pub fn log(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    /// Whether anything was logged.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Number of lines.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Joined lines (`\n` separated).
    pub fn to_string_joined(&self) -> String {
        self.lines.join("\n")
    }

    /// Joined lines, or `None` when empty (for `ToolResult.log`).
    pub fn into_option_string(self) -> Option<String> {
        if self.lines.is_empty() {
            None
        } else {
            Some(self.lines.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_log_has_no_string() {
        assert!(ToolLog::new().into_option_string().is_none());
    }

    #[test]
    fn lines_join_with_newlines() {
        let mut log = ToolLog::new();
        log.log("first");
        log.log("second");
        assert_eq!(log.to_string_joined(), "first\nsecond");
    }
}
