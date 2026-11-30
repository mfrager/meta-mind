//! Plugin manifest: `modules/<id>/manifest.json`.
//!
//! The manifest is validated **before** the library loads. The loader rejects
//! ABI mismatches, capability/graph shape violations, and missing libraries
//! without touching the live registry.

use serde::{Deserialize, Serialize};

/// Validated plugin manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Module id, e.g. `identity`. Must match `^[a-z0-9_]+$` and the directory name.
    pub id: String,
    /// Semantic version of the module.
    pub version: String,
    /// Must equal `crate::ABI_VERSION`.
    pub abi_version: u32,
    /// Library file name, e.g. `libidentity.so` (`.dylib`/`.dll` on macOS/Windows).
    pub library: String,
    /// Capabilities, each namespaced as `<id>.<verb>`, e.g. `memory.store`.
    pub capabilities: Vec<String>,
    /// Named graphs owned by the module, e.g. `urn:mm:graph:memory`.
    pub graphs: Vec<String>,
    /// Optional human-readable help per capability (parallel to `capabilities`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<Vec<String>>,
}

/// Manifest validation failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// `id` is blank or contains characters outside `^[a-z0-9_]+$`.
    BadId(String),
    /// `version` is blank.
    BadVersion(String),
    /// `abi_version != 1`.
    AbiMismatch {
        /// Found version.
        found: u32,
        /// Required version.
        expected: u32,
    },
    /// `library` is blank.
    BadLibrary(String),
    /// No capabilities declared, or a capability is not `<id>.<verb>`.
    BadCapabilities(String),
    /// No graphs declared, or a graph is not `urn:mm:graph:*`.
    BadGraphs(String),
    /// JSON deserialization failed.
    Malformed(String),
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadId(detail) => write!(formatter, "bad manifest id: {detail}"),
            Self::BadVersion(detail) => write!(formatter, "bad manifest version: {detail}"),
            Self::AbiMismatch { found, expected } => write!(
                formatter,
                "abi mismatch: found {found}, expected {expected}"
            ),
            Self::BadLibrary(detail) => write!(formatter, "bad manifest library: {detail}"),
            Self::BadCapabilities(detail) => {
                write!(formatter, "bad manifest capabilities: {detail}")
            }
            Self::BadGraphs(detail) => write!(formatter, "bad manifest graphs: {detail}"),
            Self::Malformed(detail) => write!(formatter, "malformed manifest: {detail}"),
        }
    }
}

impl std::error::Error for ManifestError {}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

fn is_valid_capability(id: &str, capability: &str) -> bool {
    let Some((prefix, verb)) = capability.split_once('.') else {
        return false;
    };
    prefix == id
        && !verb.is_empty()
        && verb
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

/// Parses and validates a manifest document.
///
/// # Errors
///
/// Returns [`ManifestError`] when the JSON is malformed or any field violates
/// the contract above. When `expected_dir` is set, the manifest `id` must
/// equal the module directory name.
pub fn validate_manifest(
    json: &str,
    expected_dir: Option<&str>,
) -> Result<PluginManifest, ManifestError> {
    let manifest: PluginManifest =
        serde_json::from_str(json).map_err(|error| ManifestError::Malformed(error.to_string()))?;
    if !is_valid_id(&manifest.id) {
        return Err(ManifestError::BadId(format!(
            "must match ^[a-z0-9_]+$, saw {:?}",
            manifest.id
        )));
    }
    if let Some(dir) = expected_dir {
        if manifest.id != dir {
            return Err(ManifestError::BadId(format!(
                "id {:?} does not match directory {:?}",
                manifest.id, dir
            )));
        }
    }
    if manifest.version.trim().is_empty() {
        return Err(ManifestError::BadVersion(
            "version must not be blank".into(),
        ));
    }
    if manifest.abi_version != crate::ABI_VERSION {
        return Err(ManifestError::AbiMismatch {
            found: manifest.abi_version,
            expected: crate::ABI_VERSION,
        });
    }
    if manifest.library.trim().is_empty() {
        return Err(ManifestError::BadLibrary(
            "library must not be blank".into(),
        ));
    }
    if manifest.capabilities.is_empty() {
        return Err(ManifestError::BadCapabilities(
            "at least one capability is required".into(),
        ));
    }
    for capability in &manifest.capabilities {
        if !is_valid_capability(&manifest.id, capability) {
            return Err(ManifestError::BadCapabilities(format!(
                "capability {capability:?} must be `<id>.<verb>` with id {:?}",
                manifest.id
            )));
        }
    }
    if manifest.graphs.is_empty() {
        return Err(ManifestError::BadGraphs(
            "at least one graph is required".into(),
        ));
    }
    for graph in &manifest.graphs {
        if !graph.starts_with("urn:mm:graph:") || graph.len() <= "urn:mm:graph:".len() {
            return Err(ManifestError::BadGraphs(format!(
                "graph {graph:?} must start with `urn:mm:graph:`"
            )));
        }
    }
    if let Some(help) = &manifest.help {
        if help.len() != manifest.capabilities.len() {
            return Err(ManifestError::BadCapabilities(format!(
                "help has {} entries but capabilities has {}",
                help.len(),
                manifest.capabilities.len()
            )));
        }
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_json() -> &'static str {
        r#"{"id":"memory","version":"1.0.0","abi_version":1,"library":"libmemory.so","capabilities":["memory.store","memory.recall"],"graphs":["urn:mm:graph:memory"]}"#
    }

    #[test]
    fn valid_manifest_passes() {
        let manifest = validate_manifest(valid_json(), Some("memory")).unwrap();
        assert_eq!(manifest.id, "memory");
        assert_eq!(manifest.capabilities.len(), 2);
    }

    #[test]
    fn manifest_matrix() {
        assert!(matches!(
            validate_manifest(
                r#"{"id":"Bad!","version":"1.0.0","abi_version":1,"library":"a.so","capabilities":["x.y"],"graphs":["urn:mm:graph:x"]}"#,
                None
            ),
            Err(ManifestError::BadId(_))
        ));
        assert!(matches!(
            validate_manifest(
                r#"{"id":"memory","version":"","abi_version":1,"library":"a.so","capabilities":["memory.x"],"graphs":["urn:mm:graph:memory"]}"#,
                None
            ),
            Err(ManifestError::BadVersion(_))
        ));
        assert!(matches!(
            validate_manifest(
                r#"{"id":"memory","version":"1.0.0","abi_version":2,"library":"a.so","capabilities":["memory.x"],"graphs":["urn:mm:graph:memory"]}"#,
                None
            ),
            Err(ManifestError::AbiMismatch { .. })
        ));
        assert!(matches!(
            validate_manifest(
                r#"{"id":"memory","version":"1.0.0","abi_version":1,"library":"","capabilities":["memory.x"],"graphs":["urn:mm:graph:memory"]}"#,
                None
            ),
            Err(ManifestError::BadLibrary(_))
        ));
        assert!(matches!(
            validate_manifest(
                r#"{"id":"memory","version":"1.0.0","abi_version":1,"library":"a.so","capabilities":[],"graphs":["urn:mm:graph:memory"]}"#,
                None
            ),
            Err(ManifestError::BadCapabilities(_))
        ));
        assert!(matches!(
            validate_manifest(
                r#"{"id":"memory","version":"1.0.0","abi_version":1,"library":"a.so","capabilities":["other.x"],"graphs":["urn:mm:graph:memory"]}"#,
                None
            ),
            Err(ManifestError::BadCapabilities(_))
        ));
        assert!(matches!(
            validate_manifest(
                r#"{"id":"memory","version":"1.0.0","abi_version":1,"library":"a.so","capabilities":["memory.x"],"graphs":[]}"#,
                None
            ),
            Err(ManifestError::BadGraphs(_))
        ));
        assert!(matches!(
            validate_manifest(
                r#"{"id":"memory","version":"1.0.0","abi_version":1,"library":"a.so","capabilities":["memory.x"],"graphs":["bogus"]}"#,
                None
            ),
            Err(ManifestError::BadGraphs(_))
        ));
        assert!(matches!(
            validate_manifest("not json", None),
            Err(ManifestError::Malformed(_))
        ));
    }

    #[test]
    fn directory_mismatch_is_rejected() {
        let error = validate_manifest(valid_json(), Some("other")).unwrap_err();
        assert!(matches!(error, ManifestError::BadId(_)));
    }
}
