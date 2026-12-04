//! `CodeConfig`: `code.retrieve_k=2`, `code.revision_rounds_per_module=5`,
//! `code.adapt.max_context_files=8`, `code.tests.require_disposition=true`.

use serde::{Deserialize, Serialize};

/// CodeFrame tunables (host-set, model-read).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CodeConfig {
    /// Top-k candidates assessed per requirement.
    pub retrieve_k: usize,
    /// Max revision rounds per module.
    pub revision_rounds_per_module: u32,
    /// Max sibling-signature files in an adapt request.
    pub max_context_files: usize,
    /// Refuse assemblies with undispositioned carried tests.
    pub require_disposition: bool,
}

impl Default for CodeConfig {
    fn default() -> Self {
        Self {
            retrieve_k: 2,
            revision_rounds_per_module: 5,
            max_context_files: 8,
            require_disposition: true,
        }
    }
}
