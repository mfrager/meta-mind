//! Client configuration: which OCI runtime binary, which image, and where
//! workspace mounts live on the host.
//!
//! Everything has a default so a daemon host works with zero configuration;
//! every field is overridable by environment for operators. Parsing is pure
//! and unit-tested; the daemon is never probed here (first `start` fails
//! loudly when no daemon answers).

use std::path::PathBuf;

/// Which CLI binary to drive (`docker` or a compatible, e.g. `podman`).
pub const DEFAULT_BINARY: &str = "docker";
/// The default guest image: small, has `sh`, no extras.
pub const DEFAULT_IMAGE: &str = "debian:stable-slim";
/// Default host directory holding one workspace dir per environment.
pub const DEFAULT_WORKSPACE_ROOT: &str = "data/core/container-workspaces";

/// How to reach the container runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerConfig {
    /// CLI binary (`docker` by default).
    pub binary: String,
    /// Guest image for every environment.
    pub image: String,
    /// Host directory holding one workspace dir per environment.
    pub workspace_root: PathBuf,
}

impl Default for ContainerConfig {
    fn default() -> Self {
        Self {
            binary: DEFAULT_BINARY.into(),
            image: DEFAULT_IMAGE.into(),
            workspace_root: PathBuf::from(DEFAULT_WORKSPACE_ROOT),
        }
    }
}

impl ContainerConfig {
    /// Read overrides from the environment; missing keys keep the defaults.
    ///
    /// - `MM_CONTAINER_RUNTIME`: CLI binary (e.g. `podman`).
    /// - `MM_CONTAINER_IMAGE`: guest image.
    /// - `MM_CONTAINER_WORKSPACE_ROOT`: host workspace directory.
    pub fn from_env() -> Self {
        let mut config = Self::default();
        if let Some(binary) = std::env::var("MM_CONTAINER_RUNTIME")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
        {
            config.binary = binary;
        }
        if let Some(image) = std::env::var("MM_CONTAINER_IMAGE")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
        {
            config.image = image;
        }
        if let Some(root) = std::env::var("MM_CONTAINER_WORKSPACE_ROOT")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
        {
            config.workspace_root = PathBuf::from(root);
        }
        config
    }

    /// Reject configurations the backend must never run.
    pub fn validate(&self) -> Result<(), String> {
        if self.binary.trim().is_empty() {
            return Err("container runtime binary must not be empty".into());
        }
        if self.image.trim().is_empty() {
            return Err("container image must not be empty".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_documented() {
        let config = ContainerConfig::default();
        assert_eq!(config.binary, "docker");
        assert_eq!(config.image, "debian:stable-slim");
        assert_eq!(
            config.workspace_root,
            PathBuf::from("data/core/container-workspaces")
        );
        config.validate().unwrap();
    }

    #[test]
    fn empty_fields_are_rejected() {
        let config = ContainerConfig {
            binary: "  ".into(),
            ..ContainerConfig::default()
        };
        assert!(config.validate().is_err());
        let config = ContainerConfig {
            image: String::new(),
            ..ContainerConfig::default()
        };
        assert!(config.validate().is_err());
    }
}
