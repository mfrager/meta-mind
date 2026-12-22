//! Model-facing dotted data paths and protection rules.

use crate::config::{KNOWN_DATA_ROOTS, PROTECTED_DATA_ROOTS};

pub const MAX_PATH_SEGMENTS: usize = 8;
pub const MAX_PATH_BYTES: usize = 256;
pub const MAX_NAME_CHARS: usize = 80;

const READ_ONLY_PATHS: &[&str] = &[
    "identity.role",
    "conversation.session_id",
    "conversation.turn_id",
    "conversation.history",
    "conversation.frames",
];

/// A validated model-facing dotted path. The canonical text is the exact input
/// for valid paths; the runtime never rewrites invalid input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPath {
    pub path: String,
    pub segments: Vec<String>,
}

impl ParsedPath {
    #[must_use]
    pub fn root(&self) -> &str {
        self.segments.first().map(String::as_str).unwrap_or("")
    }
}

/// Parse and validate a dotted path from Section 4.1.
pub fn parse_path(raw: &str) -> Result<ParsedPath, String> {
    if raw.is_empty() {
        return Err("path must not be empty".into());
    }
    if raw.len() > MAX_PATH_BYTES {
        return Err(format!(
            "path exceeds {MAX_PATH_BYTES} bytes ({} bytes)",
            raw.len()
        ));
    }
    if raw.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return Err(format!("path must be lowercase: `{raw}`"));
    }
    let raw_segments: Vec<&str> = raw.split('.').collect();
    if raw_segments.len() > MAX_PATH_SEGMENTS {
        return Err(format!(
            "path has {} segments; maximum is {MAX_PATH_SEGMENTS}",
            raw_segments.len()
        ));
    }
    let mut segments = Vec::with_capacity(raw_segments.len());
    for segment in raw_segments {
        if segment.is_empty() {
            return Err(format!("path has an empty segment: `{raw}`"));
        }
        let mut chars = segment.chars();
        let first = chars.next().expect("segment is non-empty");
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err(format!(
                "path segment `{segment}` must start with a lowercase letter or digit"
            ));
        }
        if !chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
        {
            return Err(format!(
                "path segment `{segment}` has a disallowed character"
            ));
        }
        segments.push(segment.to_string());
    }
    Ok(ParsedPath {
        path: segments.join("."),
        segments,
    })
}

/// True for protected roots and read-only paths. The check covers the path
/// itself and all descendants.
#[must_use]
pub fn is_protected_path(path: &str) -> bool {
    let root = path.split('.').next().unwrap_or("");
    if PROTECTED_DATA_ROOTS.contains(&root) {
        return true;
    }
    READ_ONLY_PATHS.iter().any(|prefix| {
        path == *prefix
            || path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// Validate and return a user or assistant name. Names are trimmed.
pub fn validate_name_value(value: &str, field: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(format!("{field} must not contain control characters"));
    }
    if trimmed.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "{field} must not be longer than {MAX_NAME_CHARS} characters"
        ));
    }
    Ok(trimmed.to_string())
}

/// Validate a value for a path and return the value to store.
pub fn validate_value(path: &str, value: &str) -> Result<String, String> {
    match path {
        "user.name" | "assistant.name" => validate_name_value(value, path),
        _ => Ok(value.to_string()),
    }
}

/// Resolve a path's root against the configured allowlist.
#[must_use]
pub fn root_is_allowed(path: &str, allowed_roots: &[String]) -> bool {
    let root = path.split('.').next().unwrap_or("");
    allowed_roots.iter().any(|allowed| allowed == root)
}

/// Root names from the fixed catalog in Section 4.1.
#[must_use]
pub fn known_roots() -> &'static [&'static str] {
    KNOWN_DATA_ROOTS
}

/// Encode one path segment for an internal resource IRI. Valid segments are
/// already unreserved, so this only escapes invalid bytes defensively.
#[must_use]
pub fn percent_encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_lowercase()
            || byte.is_ascii_digit()
            || byte == b'_'
            || byte == b'-'
            || byte == b'~'
        {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_paths_and_limits() {
        assert!(parse_path("user.name").is_ok());
        assert!(parse_path("a-b.c_d.e2").is_ok());
        assert!(parse_path(&"a".repeat(MAX_PATH_BYTES)).is_ok());
        assert!(parse_path(&"a".repeat(MAX_PATH_BYTES + 1)).is_err());
        assert!(parse_path("a.b.c.d.e.f.g.h").is_ok());
        assert!(parse_path("a.b.c.d.e.f.g.h.i").is_err());
    }

    #[test]
    fn invalid_syntax_is_rejected() {
        for bad in ["", ".a", "a.", "a..b", "User.name", "user/name", "user.Name", "-bad", "_bad"] {
            assert!(parse_path(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn protected_paths_are_matched_with_descendants() {
        for path in [
            "runtime",
            "runtime.system_policy",
            "process.1",
            "scheduler.jobs",
            "conversation.frames.active",
            "conversation.history.folds",
            "identity.role",
            "conversation.session_id",
        ] {
            assert!(is_protected_path(path), "{path}");
        }
        for path in ["user.name", "conversation.topic", "project.language"] {
            assert!(!is_protected_path(path), "{path}");
        }
    }

    #[test]
    fn names_are_bounded_and_trimmed() {
        assert_eq!(validate_name_value("  Ada  ", "user.name").unwrap(), "Ada");
        assert!(validate_name_value("", "user.name").is_err());
        assert!(validate_name_value("a\nb", "user.name").is_err());
        assert!(validate_name_value(&"x".repeat(81), "assistant.name").is_err());
    }
}
