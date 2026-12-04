//! Session identity and the per-session execution object.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use tokio_util::sync::CancellationToken;
use ulid::Ulid;

use mm_runtime_manager::{RuntimeLimits, RuntimeManager};

use crate::meter::SessionMeter;
use crate::pins::RuntimePin;

/// Typed session id (Ulid newtype; never a raw string at boundaries).
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct SessionId(pub Ulid);

impl SessionId {
    /// Fresh random session id.
    #[must_use]
    pub fn new() -> Self {
        Self(Ulid::from_datetime(std::time::SystemTime::now()))
    }

    /// Parse from string.
    pub fn parse(s: &str) -> Result<Self, ulid::DecodeError> {
        Ok(Self(Ulid::from_string(s)?))
    }
}

impl Default for SessionId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One execution session bound to one yoagent session.
///
/// Commands are serialized by the caller (one active command per session);
/// interpreter instances are keyed by session so two sessions never share
/// one (NC17). Cancellation flows loop → shell → manager → worker.
#[derive(Debug)]
pub struct ExecutionSession {
    id: SessionId,
    workspace_root: PathBuf,
    runtimes: Arc<RuntimeManager>,
    meter: Arc<SessionMeter>,
    cancellation: CancellationToken,
    policy_limits: RuntimeLimits,
    pins: RwLock<BTreeMap<String, RuntimePin>>,
}

impl ExecutionSession {
    /// Create a session over an initialized workspace root.
    #[must_use]
    pub fn new(
        id: SessionId,
        workspace_root: PathBuf,
        runtimes: Arc<RuntimeManager>,
        meter: Arc<SessionMeter>,
        cancellation: CancellationToken,
        policy_limits: RuntimeLimits,
    ) -> Self {
        Self {
            id,
            workspace_root,
            runtimes,
            meter,
            cancellation,
            policy_limits,
            pins: RwLock::new(BTreeMap::new()),
        }
    }

    /// Session id.
    #[must_use]
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    /// Initialized workspace root.
    #[must_use]
    pub fn workspace_root(&self) -> &PathBuf {
        &self.workspace_root
    }

    /// Shared runtime manager.
    #[must_use]
    pub fn runtimes(&self) -> &Arc<RuntimeManager> {
        &self.runtimes
    }

    /// Session meter.
    #[must_use]
    pub fn meter(&self) -> &Arc<SessionMeter> {
        &self.meter
    }

    /// Session cancellation token (child of the run token).
    #[must_use]
    pub fn cancellation(&self) -> &CancellationToken {
        &self.cancellation
    }

    /// Effective host limits for this session.
    #[must_use]
    pub fn limits(&self) -> &RuntimeLimits {
        &self.policy_limits
    }

    /// Pin the resolved runtime+version for a language (`state.json`).
    pub fn pin_runtime(&self, language: &str, pin: RuntimePin) {
        self.pins
            .write()
            .expect("session pin lock")
            .insert(language.to_owned(), pin);
    }

    /// Pinned runtime for a language, if any.
    #[must_use]
    pub fn pinned(&self, language: &str) -> Option<RuntimePin> {
        self.pins
            .read()
            .expect("session pin lock")
            .get(language)
            .cloned()
    }

    /// All pins (for `state.json` persistence).
    #[must_use]
    pub fn pins(&self) -> BTreeMap<String, RuntimePin> {
        self.pins.read().expect("session pin lock").clone()
    }
}
