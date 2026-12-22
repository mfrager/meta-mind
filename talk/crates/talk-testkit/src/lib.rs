//! `talk-testkit` — test-only fixtures for the Talk server.
//!
//! Fixtures use a real `talkd` binary, real HTTP, a scripted loopback model,
//! temporary storage, and an on-demand clock. No fixture uses a fixed port,
//! real time, the project data directory, or the public network.

#![forbid(unsafe_code)]

pub mod clock;
pub mod events;
pub mod fake_llm;
pub mod faults;
pub mod http;
pub mod server;
pub mod snapshot;
pub mod store;

pub use clock::TestClock;
pub use events::{EventError, NamedEvent, SseEvent};
pub use fake_llm::{FakeLlm, RecordedRequest, Reply, ScriptedToolCall};
pub use faults::{FaultKind, Faults};
pub use http::HttpResponse;
pub use server::TestServer;
pub use store::TempStore;
