//! `mm` operator CLI (Phase 7): remote administration for the live
//! plugin API, mirroring the `onto` connection/profile/output/dry-run
//! mechanics against the Phase 6 HTTP surface.
//!
//! The binary is a thin wrapper; this library holds the Clap tree
//! ([`cli`]) and the HTTP/profile/output layer ([`client`]) so integration
//! tests can drive dry-run goldens and live round-trips without a subprocess.

#![forbid(unsafe_code)]

pub mod cli;
pub mod client;

pub use cli::{Cli, Command};
pub use client::{Connection, EffectiveConfig, OutputFormat, RequestSpec};
