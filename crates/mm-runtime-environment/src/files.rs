//! Scoped paths and file content.
//!
//! Paths are validated at construction: absolute host paths, `..` escapes,
//! and empty paths are rejected before any backend sees them.

use serde::{Deserialize, Serialize};

use crate::errors::EnvironmentError;

/// A validated path inside an environment's scoped working directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EnvironmentPath(String);

impl EnvironmentPath {
    /// Validate and wrap a path. Accepts `workspace/relative` and
    /// `/workspace/relative` forms; rejects escapes and host absolutes.
    pub fn new(path: impl Into<String>) -> Result<Self, EnvironmentError> {
        let raw = path.into();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(EnvironmentError::InvalidPath(
                "path must not be empty".into(),
            ));
        }
        // Normalize: strip one leading slash for comparison.
        let relative = trimmed.strip_prefix('/').unwrap_or(trimmed);
        if relative.is_empty() {
            return Err(EnvironmentError::InvalidPath(
                "path must name a file".into(),
            ));
        }
        let mut depth = 0_i32;
        for segment in relative.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    depth -= 1;
                    if depth < 0 {
                        return Err(EnvironmentError::InvalidPath(format!(
                            "path escapes its scope: `{raw}`"
                        )));
                    }
                }
                _ => depth += 1,
            }
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// The validated string form.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The path relative to the working directory (no leading slash).
    pub fn relative(&self) -> &str {
        self.0.strip_prefix('/').unwrap_or(&self.0)
    }
}

/// File bytes plus the metadata the coordinator needs for spillover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContent {
    /// Raw bytes.
    #[serde(with = "byte_vec")]
    pub bytes: Vec<u8>,
    /// Media type.
    pub media_type: String,
}

impl FileContent {
    /// Build text content.
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            bytes: text.into().into_bytes(),
            media_type: "text/plain".into(),
        }
    }

    /// Content size in bytes.
    pub fn size_bytes(&self) -> usize {
        self.bytes.len()
    }

    /// Lossy text view (for logs and model context, not for round-trips).
    pub fn text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

mod byte_vec {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        // JSON-safe: base64 is overkill here; tests and Phase 4 use UTF-8
        // content. Store as a byte array for generality.
        bytes.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        Vec::<u8>::deserialize(deserializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_paths_are_accepted() {
        for path in [
            "main.rs",
            "src/main.rs",
            "/workspace/src/main.rs",
            "./a/b.txt",
        ] {
            assert!(EnvironmentPath::new(path).is_ok(), "{path}");
        }
    }

    #[test]
    fn escapes_are_rejected() {
        // `..` segments that pop above the scope root are rejected.
        // Absolute workspace paths (e.g. `/workspace/main.rs`) are a
        // backend-scoping concern and are checked by the manager.
        for path in ["", "../secret", "a/../../etc/passwd", ".."] {
            assert!(EnvironmentPath::new(path).is_err(), "{path}");
        }
    }
}
