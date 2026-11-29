//! `mm-runtime-container` — the second [`RuntimeEnvironment`]: OS-isolated
//! command execution in OCI containers (Docker/Podman CLI).
//!
//! One [`ContainerEnvironment`] owns an instance table; each live handle maps
//! to exactly one container for the handle's whole lifetime. The manager
//! ([`ContainerManager`]) adds tenant/project ownership checks on every op,
//! mirroring [`BashkitManager`][mm_runtime_bashkit::BashkitManager].
//!
//! # Why a CLI client, not an API client
//!
//! The [`DockerCliRuntime`] shells out to the `docker` (or `podman`, via
//! `MM_CONTAINER_RUNTIME`) CLI over `tokio::process`. This adds **no new
//! dependencies**, works with any OCI runtime that speaks the Docker CLI,
//! and keeps the daemon optional: boot never probes for one, and the first
//! `start` fails loudly when no daemon answers. A richer Engine-API client
//! (e.g. Bollard) is a later optimization, not a contract change — it would
//! implement the same [`ContainerRuntime`] trait.
//!
//! # Network posture
//!
//! Deny-by-default, translated to `--network none` on every container.
//! `allow:<host>,...` fails loudly as `Unsupported`: per-host egress needs a
//! reviewed user-defined network driver (Phase 7 follow-up), and the contract
//! forbids silently downgrading to full egress. The model can never grant
//! itself access — policy arrives only via [`EnvironmentConfig`].
//!
//! # Snapshots
//!
//! The backend reports `snapshots: Unsupported` and `snapshot()` returns
//! `Ok(None)`. Image/layer checkpointing is backend-future work; the
//! coordinator already falls back to fresh-environment resume, so runs stay
//! correct without it.
//!
//! # The fake runtime (tests only)
//!
//! [`FakeContainerRuntime`] emulates the container lifecycle (create/exec/
//! remove, workspace dirs, network-mode recording) while delegating command
//! semantics to an embedded virtual shell. Its audit note says so, and its
//! `enforces_os_isolation()` returns `false`. It exists so the matrix and
//! contract suites run without a daemon. Live-daemon coverage lives in
//! `tests/live.rs` (`#[ignore]`, gated on `MM_CONTAINER_LIVE=1`).
//!
//! [`RuntimeEnvironment`]: mm_runtime_environment::RuntimeEnvironment

pub mod backend;
pub mod client;
pub mod config;
pub mod manager;

pub use backend::{ContainerEnvironment, BACKEND_ID};
pub use client::{
    ContainerRuntime, ContainerSpec, DockerCliRuntime, ExecOutput, ExecSpec, FakeContainerRuntime,
};
pub use config::ContainerConfig;
pub use manager::ContainerManager;
