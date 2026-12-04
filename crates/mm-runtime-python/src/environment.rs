//! Python environment: version, packages, isolation mode.

/// How CPython runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PythonExecutionMode {
    /// One interpreter per session; globals persist (trusted only).
    Persistent,
    /// Clean namespace per execution (`--fresh`).
    Fresh,
    /// Child process the host can kill (default for model code).
    Worker,
}

/// Package/dependency environment for one task.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PythonEnvironment {
    /// Environment id (`analysis`).
    pub id: String,
    /// CPython version (`3.14.x`).
    pub python_version: String,
    /// Read-only site-packages roots.
    #[serde(default)]
    pub site_packages: Vec<String>,
    /// Lock hash; unpinned environments refuse recorded runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_lock: Option<String>,
    /// Session-local environment root.
    pub environment_root: String,
}

impl PythonEnvironment {
    /// Whether this environment may be used for a recorded run.
    #[must_use]
    pub fn is_pinned(&self) -> bool {
        self.package_lock.is_some()
    }
}
