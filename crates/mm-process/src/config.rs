//! The process pipeline configuration.
//!
//! Missing values fall back to the defaults; a present-but-invalid file fails
//! startup rather than silently changing behavior.

use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Where the default configuration lives, relative to the process cwd.
pub const DEFAULT_CONFIG_PATH: &str = "config/process.toml";

/// The whole process configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProcessConfig {
    /// Process engine tuning.
    pub process: ProcessSection,
    /// Plan defaults, including the plan builder models.
    pub plan: PlanSection,
}

/// Engine tuning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProcessSection {
    /// Accept new work. `MM_PROCESS_V1` overrides this.
    pub enabled: bool,
    /// Run parallel groups concurrently.
    pub default_parallel_enabled: bool,
    /// Parallel fan-out cap.
    pub default_max_parallel_items: usize,
    /// Batched queue consumption cap.
    pub default_batch_max_size: usize,
    /// Batch wait window.
    pub default_batch_timeout_ms: u64,
    /// Per-step deadline.
    pub default_step_timeout_ms: u64,
    /// Conversational inactivity expiry.
    pub conversational_inactivity_timeout_ms: u64,
    /// Queue depth cap per instance.
    pub queue_depth_cap: usize,
    /// Sub-process nesting cap.
    pub max_subprocess_depth: u32,
}

impl Default for ProcessSection {
    fn default() -> Self {
        Self {
            enabled: false,
            default_parallel_enabled: false,
            default_max_parallel_items: 4,
            default_batch_max_size: 10,
            default_batch_timeout_ms: 5_000,
            default_step_timeout_ms: 300_000,
            conversational_inactivity_timeout_ms: 3_600_000,
            queue_depth_cap: 1_000,
            max_subprocess_depth: 5,
        }
    }
}

/// Plan defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlanSection {
    /// Plan builder model pins. Empty means the routed turn model.
    #[serde(default)]
    pub builder: BuilderSection,
    /// Default structure (`auto`, `flat`, `tree`, `markdown`).
    pub default_structure: String,
    /// Plan time-to-live in hours.
    pub default_expires_hours: u64,
    /// Markdown plan directory.
    pub markdown_plans_dir: String,
    /// Decode repair attempts.
    pub max_decode_retries: u32,
    /// Step cap.
    pub max_steps: usize,
    /// Tree depth cap.
    pub max_tree_depth: u32,
}

impl Default for PlanSection {
    fn default() -> Self {
        Self {
            builder: BuilderSection::default(),
            default_structure: "auto".into(),
            default_expires_hours: 24,
            markdown_plans_dir: "data/plans/".into(),
            max_decode_retries: 5,
            max_steps: 50,
            max_tree_depth: 3,
        }
    }
}

/// Builder model pins. Empty means "use the routed turn model".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct BuilderSection {
    /// Classification model.
    #[serde(default)]
    pub classify_model: String,
    /// Generation model.
    #[serde(default)]
    pub generate_model: String,
    /// Decode model.
    #[serde(default)]
    pub decode_model: String,
    /// Verification model.
    #[serde(default)]
    pub judge_model: String,
}

/// Configuration failures.
#[derive(Debug, Error)]
pub enum ProcessConfigError {
    /// The file could not be read.
    #[error("process config read: {0}")]
    Io(#[from] std::io::Error),
    /// TOML parse failure.
    #[error("process config parse: {0}")]
    Toml(#[from] toml::de::Error),
    /// A constraint failed.
    #[error("process config invalid: {0}")]
    Invalid(String),
}

impl ProcessConfig {
    /// Parse a configuration document.
    pub fn from_toml(text: &str) -> Result<Self, ProcessConfigError> {
        let config: Self = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    /// Load a file. A missing file is the defaults.
    pub fn load_or_default(path: impl AsRef<Path>) -> Result<Self, ProcessConfigError> {
        let path = path.as_ref();
        if !path.exists() {
            let mut config = Self::default();
            config.apply_env();
            return Ok(config);
        }
        let text = std::fs::read_to_string(path)?;
        let mut config = Self::from_toml(&text)?;
        config.apply_env();
        Ok(config)
    }

    /// Validate cross-field constraints.
    pub fn validate(&self) -> Result<(), ProcessConfigError> {
        let process = &self.process;
        if process.default_max_parallel_items == 0 || process.default_max_parallel_items > 32 {
            return Err(ProcessConfigError::Invalid(
                "process.default_max_parallel_items must be 1..=32".into(),
            ));
        }
        if process.default_batch_max_size == 0 || process.default_batch_max_size > 100 {
            return Err(ProcessConfigError::Invalid(
                "process.default_batch_max_size must be 1..=100".into(),
            ));
        }
        if process.default_batch_timeout_ms < 100 {
            return Err(ProcessConfigError::Invalid(
                "process.default_batch_timeout_ms must be >= 100".into(),
            ));
        }
        if process.default_step_timeout_ms < 1_000 {
            return Err(ProcessConfigError::Invalid(
                "process.default_step_timeout_ms must be >= 1000".into(),
            ));
        }
        if process.max_subprocess_depth == 0 || process.max_subprocess_depth > 10 {
            return Err(ProcessConfigError::Invalid(
                "process.max_subprocess_depth must be 1..=10".into(),
            ));
        }
        if process.queue_depth_cap == 0 {
            return Err(ProcessConfigError::Invalid(
                "process.queue_depth_cap must be positive".into(),
            ));
        }
        if !["auto", "flat", "tree", "markdown"].contains(&self.plan.default_structure.as_str()) {
            return Err(ProcessConfigError::Invalid(
                "plan.default_structure must be auto, flat, tree, or markdown".into(),
            ));
        }
        if self.plan.default_expires_hours == 0 {
            return Err(ProcessConfigError::Invalid(
                "plan.default_expires_hours must be positive".into(),
            ));
        }
        if self.plan.max_steps == 0 || self.plan.max_steps > 50 {
            return Err(ProcessConfigError::Invalid(
                "plan.max_steps must be 1..=50".into(),
            ));
        }
        if self.plan.max_tree_depth == 0 || self.plan.max_tree_depth > 5 {
            return Err(ProcessConfigError::Invalid(
                "plan.max_tree_depth must be 1..=5".into(),
            ));
        }
        if self.plan.max_decode_retries == 0 || self.plan.max_decode_retries > 10 {
            return Err(ProcessConfigError::Invalid(
                "plan.max_decode_retries must be 1..=10".into(),
            ));
        }
        Ok(())
    }

    /// Read `MM_PROCESS_V1` from the environment.
    pub fn apply_env(&mut self) {
        if let Ok(value) = std::env::var("MM_PROCESS_V1") {
            let value = value.trim().to_ascii_lowercase();
            self.process.enabled =
                value == "1" || value == "true" || value == "yes" || value == "on";
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_off_and_valid() {
        let config = ProcessConfig::default();
        assert!(!config.process.enabled);
        assert_eq!(config.process.default_max_parallel_items, 4);
        config.validate().unwrap();
    }

    #[test]
    fn invalid_values_are_refused() {
        assert!(ProcessConfig::from_toml("[process]\ndefault_max_parallel_items = 0\n").is_err());
        assert!(ProcessConfig::from_toml("[plan]\ndefault_structure = \"graph\"\n").is_err());
        assert!(ProcessConfig::from_toml("[plan]\nmax_steps = 51\n").is_err());
        assert!(ProcessConfig::from_toml("[process]\nmax_subprocess_depth = 11\n").is_err());
    }

    #[test]
    fn the_checked_in_file_parses() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/process.toml");
        let config = ProcessConfig::load_or_default(path).unwrap();
        assert!(!config.process.enabled);
        assert_eq!(config.plan.default_expires_hours, 24);
    }
}
