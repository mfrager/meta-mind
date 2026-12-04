//! Parse a V8 stack frame into a structured diagnostic.

use mm_runtime_manager::RuntimeDiagnostic;

/// First `at … (file:line:col)` frame in `stderr`, if any.
#[must_use]
pub fn parse_stack(stderr: &str) -> Option<RuntimeDiagnostic> {
    for line in stderr.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("at ") else {
            continue;
        };
        // Forms: `at fn (path:line:col)` or `at path:line:col`.
        let paren = rest
            .rsplit_once('(')
            .and_then(|(_, inner)| inner.strip_suffix(')'))
            .unwrap_or(rest);
        let mut parts = paren.rsplit(':');
        let col = parts.next()?.parse::<u32>().ok()?;
        let row = parts.next()?.parse::<u32>().ok()?;
        let file: String = parts
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(":");
        if file.is_empty() {
            continue;
        }
        return Some(RuntimeDiagnostic {
            kind: "exception".into(),
            message: trimmed.chars().take(300).collect(),
            file: Some(file),
            line: Some(row),
            column: Some(col),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paren_frame() {
        let err = "Error: boom\n    at main (/tmp/x/exec-1.js:3:7)\n    at node:internal/main:1:1";
        let diagnostic = parse_stack(err).expect("frame");
        assert_eq!(diagnostic.kind, "exception");
        assert_eq!(diagnostic.file.as_deref(), Some("/tmp/x/exec-1.js"));
        assert_eq!(diagnostic.line, Some(3));
        assert_eq!(diagnostic.column, Some(7));
    }

    #[test]
    fn parses_bare_frame() {
        let err = "    at /tmp/x/a.js:10:2";
        let diagnostic = parse_stack(err).expect("frame");
        assert_eq!(diagnostic.file.as_deref(), Some("/tmp/x/a.js"));
        assert_eq!(diagnostic.line, Some(10));
    }

    #[test]
    fn no_frame_no_diagnostic() {
        assert!(parse_stack("ok\n").is_none());
    }
}
