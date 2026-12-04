//! `mm-primitive-messaging` — Phase 5 COMPOSE messaging (O5).
//!
//! Directed messages between primitives: a primitive emits requirements or
//! context to named recipients; the recipient owns its artifact and applies
//! them. Delivery is verbatim (payload bytes never rewritten), possibly
//! within the same round. The bus is in-process; [`Mailbox`] is the
//! file-backed projection (`mailbox/<primitive>/inbox.jsonl`) the model
//! reads through the shell.

#![forbid(unsafe_code)]

pub mod bus;
pub mod cli;
pub mod mailbox;

pub use bus::{BusError, MessageBus, SendOutcome};
pub use cli::{mailbox_cli, CliOutput};
pub use mailbox::Mailbox;
