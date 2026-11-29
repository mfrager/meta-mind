//! `mm-runtime-bashkit` — the first real [`RuntimeEnvironment`]: a hardened,
//! in-process virtual shell on bashkit 0.22.
//!
//! One [`BashkitEnvironment`] owns an instance table; each live handle maps to
//! exactly one `bashkit::Bash` interpreter for the handle's whole lifetime —
//! the interpreter is **never** recreated per `exec()`, because persistence
//! of cwd, variables, and files across calls depends on it. The manager
//! ([`BashkitManager`]) adds tenant/project ownership checks on every op.
//!
//! # Hardened v1 profile (effective numbers)
//!
//! Every environment starts from bashkit's `Hardened` execution profile and
//! then applies Meta-Mind's explicit overrides (see [`profile`]):
//!
//! - per-execution: `max_commands` (default 1,000), wall timeout (default
//!   30 s, per-call overrides only tighten), function depth capped at 16
//!   (bashkit's host-stack ceiling — larger configured values are clamped,
//!   never silently exceeded).
//! - session-accumulated: `max_total_commands` (default 100,000) and
//!   `max_exec_calls`, enforced by bashkit itself, plus an in-Rust
//!   session-output-byte pre-check (default 64 MiB) so fan-out into many
//!   small calls cannot evade the budget.
//! - filesystem quota: 64 MiB total, 8 MiB per file (see [`profile`]).
//! - output: truncated to `max_stdout_bytes` per stream (default 512 KiB)
//!   with exact byte totals kept for the coordinator's spillover decision.
//!
//! # Isolation honesty
//!
//! The descriptor is [`IsolationKind::InProcessVirtual`][mm_isolation]: a
//! bounded virtual shell, **not** an OS sandbox. No host process is ever
//! spawned, no host file is ever touched: `realfs`/host mounts are not
//! compiled in, and `FilesystemKind::Host`/`Mounted` configurations are
//! refused at `start`. Stronger isolation waits for Phase 7.
//!
//! # Network posture
//!
//! Deny-by-default. The crate enables bashkit's `http_client` feature so the
//! manager-owned [`NetworkAllowlist`][bashkit::NetworkAllowlist] actually
//! governs something; with an empty allowlist every egress attempt fails.
//! The allowlist is built from [`NetworkPolicy`][mm_policy] at `start` — the
//! model can never grant itself access via command or env — and the
//! effective policy is recorded in [`BashkitEnvironment::describe`] plus the
//! start/stop lifecycle events.
//!
//! [`RuntimeEnvironment`]: mm_runtime_environment::RuntimeEnvironment
//! [`BashkitEnvironment`]: backend::BashkitEnvironment
//! [`BashkitManager`]: manager::BashkitManager
//! [`profile`]: profile
//! [mm_isolation]: mm_runtime_environment::IsolationKind
//! [mm_policy]: mm_runtime_environment::NetworkPolicy

pub mod backend;
pub mod fs;
pub mod inspect;
pub mod manager;
pub mod network;
pub mod profile;
pub mod tool;

pub use backend::BashkitEnvironment;
pub use inspect::{inspect_script, ScriptHint};
pub use manager::BashkitManager;
pub use tool::{
    bash_tool_def, error_for_env_error, parse_bash_args, payload_for_result, request_for_args,
    BashToolArgError, BashToolArgs, RuntimeToolDef, BASH_TOOL_NAME,
};
