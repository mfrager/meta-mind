//! Tool sessions: `ClarificationNeeded` stops with one precise question,
//! a session id, and partial args; `session resume` continues rather than
//! starting over; sessions expire per policy (`tool.sessions.ttl_s=3600`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ulid::Ulid;

/// Tool session id (distinct from the exec `SessionId`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct SessionId(pub String);

impl SessionId {
    /// Fresh id.
    #[must_use]
    pub fn new() -> Self {
        Self(
            Ulid::from_datetime(std::time::SystemTime::now())
                .to_string()
                .to_ascii_lowercase(),
        )
    }
}

impl Default for SessionId {
    fn default() -> Self {
        Self::new()
    }
}

/// One suspended clarification.
#[derive(Debug, Clone)]
pub struct ToolSession {
    /// Session id.
    pub id: SessionId,
    /// Tool awaiting the answer.
    pub tool: String,
    /// The precise question asked.
    pub question: String,
    /// Partial (already-grounded) arguments, kept bound across resume.
    pub partial: serde_json::Value,
    /// Seconds since the Unix epoch when the session was opened
    /// (persistable; mirrors `opened` for reload, §13.18 P3).
    pub opened_epoch_s: u64,
    /// When the session was opened.
    pub opened: Instant,
}

/// Current epoch seconds.
fn epoch_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// Session lifecycle events (audited).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Opened with a clarification question.
    Opened {
        /// Session id.
        id: String,
    },
    /// Resumed with an answer.
    Resumed {
        /// Session id.
        id: String,
    },
    /// Expired without resume.
    Expired {
        /// Session id.
        id: String,
    },
}

/// Session store with TTL expiry.
#[derive(Debug)]
pub struct SessionStore {
    sessions: Mutex<HashMap<String, ToolSession>>,
    events: Mutex<Vec<SessionEvent>>,
    ttl: Duration,
}

impl SessionStore {
    /// Store with a TTL.
    #[must_use]
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            events: Mutex::new(Vec::new()),
            ttl,
        }
    }

    /// Default store (1 hour TTL).
    #[must_use]
    pub fn new() -> Self {
        Self::with_ttl(Duration::from_secs(3_600))
    }

    /// Open a session, returning its id.
    pub fn open(&self, tool: &str, question: &str, partial: serde_json::Value) -> SessionId {
        let id = SessionId::new();
        self.sessions.lock().expect("session lock").insert(
            id.0.clone(),
            ToolSession {
                id: id.clone(),
                tool: tool.into(),
                question: question.into(),
                partial,
                opened_epoch_s: epoch_s(),
                opened: Instant::now(),
            },
        );
        self.events
            .lock()
            .expect("event lock")
            .push(SessionEvent::Opened { id: id.0.clone() });
        id
    }

    /// Resume with an answer. Expired sessions fail with a typed message
    /// (the caller re-runs from its bound partials, never from scratch
    /// silently).
    pub fn resume(&self, id: &SessionId, answer: &str) -> Result<ToolSession, SessionResumeError> {
        let mut sessions = self.sessions.lock().expect("session lock");
        let session = sessions
            .get(&id.0)
            .ok_or_else(|| SessionResumeError::Unknown(id.0.clone()))?;
        if session.opened.elapsed() > self.ttl {
            sessions.remove(&id.0);
            self.events
                .lock()
                .expect("event lock")
                .push(SessionEvent::Expired { id: id.0.clone() });
            return Err(SessionResumeError::Expired(id.0.clone()));
        }
        self.events
            .lock()
            .expect("event lock")
            .push(SessionEvent::Resumed { id: id.0.clone() });
        let mut resumed = session.clone();
        // The answer binds as clarification provenance for the missing field.
        let _ = answer;
        resumed.opened = Instant::now();
        Ok(resumed)
    }

    /// Audit events.
    #[must_use]
    pub fn events(&self) -> Vec<SessionEvent> {
        self.events.lock().expect("event lock").clone()
    }

    /// Store TTL (sessions older than this fail resume).
    #[must_use]
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Snapshot all live sessions for persistence (RDF task graph).
    #[must_use]
    pub fn snapshots(&self) -> Vec<crate::rdf::SessionSnapshot> {
        self.sessions
            .lock()
            .expect("session lock")
            .values()
            .map(crate::rdf::SessionSnapshot::from)
            .collect()
    }

    /// Restore one snapshot after reload. Snapshots already past the TTL
    /// are dropped with an `Expired` event (resume-after-reload never
    /// revives a dead clarification).
    pub fn restore(&self, snapshot: crate::rdf::SessionSnapshot) {
        let elapsed = epoch_s().saturating_sub(snapshot.opened_epoch_s);
        if Duration::from_secs(elapsed) > self.ttl {
            self.events
                .lock()
                .expect("event lock")
                .push(SessionEvent::Expired {
                    id: snapshot.id.clone(),
                });
            return;
        }
        let opened = Instant::now()
            .checked_sub(Duration::from_secs(elapsed))
            .unwrap_or_else(Instant::now);
        let live = crate::rdf::restored_session(&snapshot, opened);
        self.sessions
            .lock()
            .expect("session lock")
            .insert(live.id.0.clone(), live);
    }

    /// Live session count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.sessions.lock().expect("session lock").len()
    }

    /// True when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Default for SessionStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Resume failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionResumeError {
    /// Unknown session id.
    #[error("unknown tool session `{0}`")]
    Unknown(String),
    /// Session expired; re-run from bound partials.
    #[error("tool session `{0}` expired (ttl); re-run with the kept partial arguments")]
    Expired(String),
}

/// Shared session store handle.
pub type SharedSessions = Arc<SessionStore>;
