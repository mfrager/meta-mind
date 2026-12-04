//! `mm-runtime-manager` — Phase 1 runtime plane (§14.5–§14.6, §14.15).
//!
//! Owns the backend contract (`RuntimeBackend`/`RuntimeRequest`/`Output`/
//! `Context`/`Filesystem`), the backend registry, language→runtime
//! resolution, and lifecycle rules. Deliberately depends on std/async only:
//! **no yoagent, no bashkit** (O16, §14.1 boundary rule).

#![forbid(unsafe_code)]

pub mod backend;
pub mod errors;
pub mod filesystem;
pub mod instance;
pub mod limits;
pub mod registry;
pub mod request;

pub use backend::{RuntimeBackend, RuntimeHealth, RuntimeInfo};
pub use errors::RuntimeError;
pub use filesystem::{FilesystemEntry, FilesystemError, FilesystemMetadata, RuntimeFilesystem};
pub use instance::{InstanceState, RuntimeInstanceDesc};
pub use limits::RuntimeLimits;
pub use registry::RuntimeManager;
pub use request::{
    ExecutionMode, RuntimeArtifact, RuntimeContext, RuntimeDiagnostic, RuntimeOutput,
    RuntimeRequest,
};

/// Newtype runtime identifier (`cpython-pyo3`, `node`, `mock-echo`).
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct RuntimeId(pub String);

impl RuntimeId {
    /// Wrap a runtime id string.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

impl std::fmt::Display for RuntimeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Mock backend used by P1 tests and the `runtime list` smoke path.
///
/// Echoes the request source into stdout, records every request, and can
/// fail on demand (unavailable / timeout / panic paths). Proves O16 dispatch
/// works without an interpreter.
pub mod mock {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// Scripted outcome for the next execution.
    #[derive(Debug, Clone)]
    pub enum MockBehavior {
        /// Succeed with canned stdout/stderr/exit.
        Succeed {
            /// Stdout bytes.
            stdout: Vec<u8>,
            /// Stderr bytes.
            stderr: Vec<u8>,
            /// Exit code.
            exit_code: i32,
        },
        /// Fail as infrastructure (`Err`).
        FailUnavailable(String),
        /// Fail as timeout (`Err` timeout).
        FailTimeout,
    }

    /// A `RuntimeBackend` that echoes source and records requests.
    #[derive(Debug, Clone)]
    pub struct MockRuntime {
        id: RuntimeId,
        languages: Vec<String>,
        version: String,
        recorded: Arc<Mutex<Vec<RuntimeRequest>>>,
        scripted: Arc<Mutex<VecDeque<MockBehavior>>>,
    }

    impl MockRuntime {
        /// New mock serving `languages` (default `["mock"]`).
        #[must_use]
        pub fn new(id: &str, languages: Vec<String>, version: &str) -> Self {
            Self {
                id: RuntimeId::new(id),
                languages,
                version: version.into(),
                recorded: Arc::new(Mutex::new(Vec::new())),
                scripted: Arc::new(Mutex::new(VecDeque::new())),
            }
        }

        /// Default echo backend (`mock-echo`, language `mock`).
        #[must_use]
        pub fn echo() -> Self {
            Self::new("mock-echo", vec!["mock".into()], "0.1.0")
        }

        /// Queue one scripted outcome for the next execution.
        pub fn push_behavior(&self, behavior: MockBehavior) {
            self.scripted.lock().expect("mock lock").push_back(behavior);
        }

        /// Every request received so far (for dispatch assertions).
        #[must_use]
        pub fn recorded(&self) -> Vec<RuntimeRequest> {
            self.recorded.lock().expect("mock lock").clone()
        }
    }

    #[async_trait::async_trait]
    impl RuntimeBackend for MockRuntime {
        fn id(&self) -> RuntimeId {
            self.id.clone()
        }

        fn languages(&self) -> Vec<String> {
            self.languages.clone()
        }

        fn info(&self) -> RuntimeInfo {
            RuntimeInfo {
                id: self.id.clone(),
                languages: self.languages.clone(),
                version: self.version.clone(),
                isolation: "in-process-mock".into(),
                healthy: true,
            }
        }

        async fn execute(
            &self,
            request: RuntimeRequest,
            _ctx: RuntimeContext,
        ) -> Result<RuntimeOutput, RuntimeError> {
            self.recorded
                .lock()
                .expect("mock lock")
                .push(request.clone());
            if let Some(behavior) = self.scripted.lock().expect("mock lock").pop_front() {
                match behavior {
                    MockBehavior::Succeed {
                        stdout,
                        stderr,
                        exit_code,
                    } => {
                        return Ok(RuntimeOutput::script_result(
                            self.id.clone(),
                            self.version.clone(),
                            stdout,
                            stderr,
                            exit_code,
                        ));
                    }
                    MockBehavior::FailUnavailable(msg) => {
                        return Err(RuntimeError::Unavailable(msg));
                    }
                    MockBehavior::FailTimeout => {
                        return Err(RuntimeError::Timeout {
                            limit_ms: request.timeout.as_millis() as u64,
                        });
                    }
                }
            }
            // Default: echo source so dispatch is observable without an interpreter.
            let mut stdout = b"mock-exec: ".to_vec();
            stdout.extend_from_slice(request.source.as_bytes());
            Ok(RuntimeOutput::script_result(
                self.id.clone(),
                self.version.clone(),
                stdout,
                Vec::new(),
                0,
            ))
        }

        async fn interrupt(&self, _execution_id: &str) -> Result<(), RuntimeError> {
            Ok(())
        }

        async fn health_check(&self) -> Result<RuntimeHealth, RuntimeError> {
            Ok(RuntimeHealth {
                id: self.id.clone(),
                healthy: true,
                detail: "mock ok".into(),
            })
        }
    }

    /// Timeout used by the `FailTimeout` arm in tests.
    #[allow(dead_code)]
    pub fn default_timeout() -> Duration {
        Duration::from_millis(30_000)
    }
}
