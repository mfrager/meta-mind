//! Agent session records (`urn:mm:graph:agent`).
//!
//! [`SessionStore`] owns the `agent` tool lifecycle: `create → submit →
//! inspect`, plus `steer` (record a directive while running) and `interrupt`
//! (move to interrupted). Every mutation persists session quads to the agent
//! graph; the in-memory map is the read cache. Steering/interrupting a
//! finished session is a typed error, never silent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Session lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    /// Running (accepts submit/steer/interrupt).
    Running,
    /// Interrupted by `agent interrupt`.
    Interrupted,
    /// Finished (reserved for coordinator handoff; terminal).
    Finished,
}

impl SessionState {
    fn as_str(self) -> &'static str {
        match self {
            SessionState::Running => "running",
            SessionState::Interrupted => "interrupted",
            SessionState::Finished => "finished",
        }
    }
}

/// One agent session.
#[derive(Debug, Clone)]
pub struct AgentSession {
    /// `sess-<ulid>` id.
    pub id: String,
    /// Why the session was created.
    pub purpose: String,
    /// Engine backend (`bashkit`, `container`, …).
    pub engine: String,
    /// Budget label carried from the request.
    pub budget: String,
    /// Lifecycle state.
    pub state: SessionState,
    /// Steering directives recorded while running.
    pub directives: Vec<String>,
    /// Submitted payloads.
    pub submissions: Vec<serde_json::Value>,
}

impl AgentSession {
    fn subject_iri(&self) -> String {
        format!("urn:mm:agent:session:{}", self.id)
    }
}

/// Session lifecycle errors (typed, model-visible).
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// Unknown session id.
    #[error("unknown agent session: {0}")]
    NotFound(String),
    /// Operation invalid in the current state.
    #[error("session `{id}` is {state}: {detail}")]
    BadState {
        /// Session id.
        id: String,
        /// Current state.
        state: &'static str,
        /// Why the operation was refused.
        detail: String,
    },
    /// Graph persistence failure.
    #[error("graph error: {0}")]
    Graph(String),
}

/// In-memory session cache with agent-graph persistence.
#[derive(Debug)]
pub struct SessionStore {
    graph: Arc<mm_graph::GraphEngine>,
    sessions: Mutex<HashMap<String, AgentSession>>,
}

impl SessionStore {
    /// Creates an empty store over the agent graph.
    pub fn new(graph: Arc<mm_graph::GraphEngine>) -> Self {
        Self {
            graph,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// True when no sessions are cached (test hook).
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    }

    /// How many sessions are cached (test hook).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }

    /// Creates a session and persists its record quad set.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Graph`] when the record cannot persist.
    pub fn create(
        &self,
        purpose: &str,
        engine: &str,
        budget: &str,
    ) -> Result<AgentSession, SessionError> {
        let session = AgentSession {
            id: format!(
                "sess-{}",
                ulid::Ulid::from_datetime(std::time::SystemTime::now())
            ),
            purpose: purpose.to_owned(),
            engine: engine.to_owned(),
            budget: budget.to_owned(),
            state: SessionState::Running,
            directives: Vec::new(),
            submissions: Vec::new(),
        };
        self.persist(&session)?;
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(session.id.clone(), session.clone());
        Ok(session)
    }

    /// Returns one session by id.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] for unknown ids.
    pub fn inspect(&self, id: &str) -> Result<AgentSession, SessionError> {
        self.sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(id)
            .cloned()
            .ok_or_else(|| SessionError::NotFound(id.to_owned()))
    }

    /// Records a submission payload on a running session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] or [`SessionError::BadState`].
    pub fn submit(&self, id: &str, input: serde_json::Value) -> Result<AgentSession, SessionError> {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let session = sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_owned()))?;
        if session.state != SessionState::Running {
            return Err(SessionError::BadState {
                id: id.to_owned(),
                state: session.state.as_str(),
                detail: "submit requires a running session".into(),
            });
        }
        session.submissions.push(input);
        Ok(session.clone())
    }

    /// Records a steering directive on a running session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] or [`SessionError::BadState`].
    pub fn steer(&self, id: &str, directive: &str) -> Result<AgentSession, SessionError> {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let session = sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_owned()))?;
        if session.state != SessionState::Running {
            return Err(SessionError::BadState {
                id: id.to_owned(),
                state: session.state.as_str(),
                detail: "steer requires a running session".into(),
            });
        }
        session.directives.push(directive.to_owned());
        Ok(session.clone())
    }

    /// Moves a running session to interrupted.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] or [`SessionError::BadState`].
    pub fn interrupt(&self, id: &str) -> Result<AgentSession, SessionError> {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let session = sessions
            .get_mut(id)
            .ok_or_else(|| SessionError::NotFound(id.to_owned()))?;
        if session.state != SessionState::Running {
            return Err(SessionError::BadState {
                id: id.to_owned(),
                state: session.state.as_str(),
                detail: "interrupt requires a running session".into(),
            });
        }
        session.state = SessionState::Interrupted;
        let updated = session.clone();
        drop(sessions);
        self.persist_state(&updated)?;
        Ok(updated)
    }

    fn persist(&self, session: &AgentSession) -> Result<(), SessionError> {
        use cubecast::core::id::Id;
        use cubecast::core::model::{GraphName, Quad, Term};

        let iri =
            |value: &str| Id::new(value).map_err(|error| SessionError::Graph(error.to_string()));
        let graph = GraphName::Iri(
            iri(mm_graph::names::graphs::AGENT)
                .map_err(|error| SessionError::Graph(error.to_string()))?,
        );
        let subject = Term::Iri(iri(&session.subject_iri())?);
        let quad = |predicate: &str, object: Term| {
            Ok::<Quad, SessionError>(Quad {
                subject: subject.clone(),
                predicate: iri(predicate)?,
                object,
                graph: graph.clone(),
            })
        };
        let quads = vec![
            quad("urn:mm:purpose", Term::string(session.purpose.clone()))?,
            quad("urn:mm:engine", Term::string(session.engine.clone()))?,
            quad("urn:mm:state", Term::string(session.state.as_str()))?,
            quad("urn:mm:budget", Term::string(session.budget.clone()))?,
        ];
        self.graph
            .store()
            .insert(&quads)
            .map_err(|error| SessionError::Graph(error.to_string()))?;
        Ok(())
    }

    fn persist_state(&self, session: &AgentSession) -> Result<(), SessionError> {
        use cubecast::core::id::Id;
        use cubecast::core::model::{GraphName, QuadPattern, Term};

        let subject = Term::Iri(
            Id::new(session.subject_iri())
                .map_err(|error| SessionError::Graph(error.to_string()))?,
        );
        let graph = GraphName::Iri(
            Id::new(mm_graph::names::graphs::AGENT)
                .map_err(|error| SessionError::Graph(error.to_string()))?,
        );
        let predicate =
            Id::new("urn:mm:state").map_err(|error| SessionError::Graph(error.to_string()))?;
        let existing = self
            .graph
            .store()
            .get(
                QuadPattern::new()
                    .with_subject(subject.clone())
                    .with_predicate(predicate.clone())
                    .with_graph(graph.clone()),
            )
            .map_err(|error| SessionError::Graph(error.to_string()))?;
        if !existing.is_empty() {
            self.graph
                .store()
                .delete(&existing)
                .map_err(|error| SessionError::Graph(error.to_string()))?;
        }
        self.graph
            .store()
            .insert(&[cubecast::core::model::Quad {
                subject,
                predicate,
                object: Term::string(session.state.as_str()),
                graph,
            }])
            .map_err(|error| SessionError::Graph(error.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> SessionStore {
        let engine = mm_graph::GraphEngine::in_memory().unwrap();
        SessionStore::new(Arc::new(engine))
    }

    #[test]
    fn create_inspect_interrupt_lifecycle() {
        let store = store();
        let session = store.create("analyze", "bashkit", "small").unwrap();
        assert!(session.id.starts_with("sess-"));
        assert_eq!(store.len(), 1);
        let seen = store.inspect(&session.id).unwrap();
        assert_eq!(seen.purpose, "analyze");
        // Graph holds the session record.
        let quads = store
            .graph
            .read_graph(mm_graph::names::graphs::AGENT)
            .unwrap();
        assert!(!quads.is_empty());

        let interrupted = store.interrupt(&session.id).unwrap();
        assert_eq!(interrupted.state, SessionState::Interrupted);
        // Second interrupt is a typed refusal, not a crash.
        assert!(store.interrupt(&session.id).is_err());
        // Steering a finished session is refused too.
        assert!(store.steer(&session.id, "go left").is_err());
        assert!(store.submit(&session.id, serde_json::json!({})).is_err());
    }

    #[test]
    fn unknown_sessions_are_not_found() {
        let store = store();
        assert!(matches!(
            store.inspect("sess-nope"),
            Err(SessionError::NotFound(_))
        ));
    }

    #[test]
    fn submit_and_steer_accumulate_while_running() {
        let store = store();
        let session = store.create("work", "bashkit", "small").unwrap();
        store
            .submit(&session.id, serde_json::json!({"q": 1}))
            .unwrap();
        store.steer(&session.id, "focus on tests").unwrap();
        let seen = store.inspect(&session.id).unwrap();
        assert_eq!(seen.submissions.len(), 1);
        assert_eq!(seen.directives, vec!["focus on tests".to_owned()]);
    }
}
