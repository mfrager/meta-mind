//! `mm-runtime-python` — Phase 3 CPython backend (S4–S5, V15 partial, V16).
//!
//! The real interpreter behind `runtime.python.enabled`. Modes:
//! `Persistent` (one interpreter per session), `Fresh` (clean namespace
//! per execution), `Worker` (child `python3` the host can kill — the
//! default for model-generated code, §14.13). PyO3 in-process modes are
//! behind the `python` Cargo feature (off by default); without it the
//! crate still builds and serves worker mode.
//!
//! PyO3 is integration, not a sandbox: in-process execution requires an
//! explicit host policy flag and a trusted-task marker.

#![forbid(unsafe_code)]

pub mod backend;
pub mod diagnostics;
pub mod dispatch;
pub mod environment;

pub use backend::{PyO3Backend, PythonExecutionConfig};
pub use diagnostics::{parse_traceback, RuntimeDiagnosticExt};
pub use dispatch::{parse_python_args, render_shell_result, PythonArguments};
pub use environment::PythonEnvironment;
