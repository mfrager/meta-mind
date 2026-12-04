//! Exception → `RuntimeDiagnostic` mapping (NC16: a Python exception is
//! a normal nonzero result, never a host failure).

use mm_runtime_manager::RuntimeDiagnostic;

/// Parse a CPython traceback tail into one diagnostic.
#[must_use]
pub fn parse_traceback(stderr: &str) -> Option<mm_runtime_manager::RuntimeDiagnostic> {
    // Last `File "...", line N` frame + trailing `ErrorType: message`.
    let mut file = None;
    let mut line = None;
    for raw in stderr.lines() {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("File \"") {
            if let Some((path, tail)) = rest.split_once("\", line ") {
                if let Some(number) = tail.split(|c: char| !c.is_ascii_digit()).next() {
                    if let Ok(number) = number.parse::<u32>() {
                        file = Some(path.to_string());
                        line = Some(number);
                    }
                }
            }
        }
    }
    let last = stderr.lines().rfind(|line| !line.trim().is_empty())?;
    let (kind, message) =
        last.split_once(':')
            .map_or(("Exception", last.trim()), |(kind, message)| {
                (
                    kind.trim().rsplit(' ').next().unwrap_or(kind.trim()),
                    message.trim(),
                )
            });
    Some(mm_runtime_manager::RuntimeDiagnostic {
        kind: kind.into(),
        message: message.into(),
        file,
        line,
        column: None,
    })
}

/// Extension: attach a traceback diagnostic to an output.
pub trait RuntimeDiagnosticExt {
    /// Push a parsed traceback diagnostic when `stderr` carries one.
    fn with_traceback(self, stderr: &str) -> Self;
}

impl RuntimeDiagnosticExt for mm_runtime_manager::RuntimeOutput {
    fn with_traceback(mut self, stderr: &str) -> Self {
        if let Some(diagnostic) = parse_traceback(stderr) {
            self.diagnostics.push(diagnostic);
        }
        self
    }
}

/// Convenience for tests: build an exception diagnostic directly.
#[must_use]
pub fn exception_diagnostic(message: &str) -> RuntimeDiagnostic {
    RuntimeDiagnostic {
        kind: "Exception".into(),
        message: message.into(),
        file: None,
        line: None,
        column: None,
    }
}
