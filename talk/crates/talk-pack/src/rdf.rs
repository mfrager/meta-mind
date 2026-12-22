//! Talk RDF store: user profile, sessions, and messages.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, QuadPattern, Term};
use mm_graph::names::{graphs, PERSON_USER};
use mm_graph::GraphEngine;
use ulid::Ulid;

use crate::error::TalkError;
use crate::runtime::{ConversationHistory, IdentityService, StoredMessage};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const ROLE_PRED: &str = "urn:mm:role";
const NAME_PRED: &str = "urn:mm:name";
const TALK_SESSION_PREFIX: &str = "urn:mm:talk:session:";
const TALK_MESSAGE_PREFIX: &str = "urn:mm:talk:message:";
const TALK_SESSION_TYPE: &str = "urn:mm:talk:Session";
const TALK_MESSAGE_TYPE: &str = "urn:mm:talk:Message";
const IN_SESSION: &str = "urn:mm:talk:inSession";
const ROLE: &str = "urn:mm:talk:role";
const CONTENT: &str = "urn:mm:talk:content";
const SEQ: &str = "urn:mm:talk:seq";
const TOOL_CALL_ID: &str = "urn:mm:talk:toolCallId";
const TOOL_NAME: &str = "urn:mm:talk:toolName";

/// The Talk RDF store. One engine over the Talk graph directory.
pub struct RdfStore {
    engine: GraphEngine,
    write_lock: Mutex<()>,
    ids: Mutex<ulid::Generator>,
    fail_next_commit: AtomicBool,
}

impl std::fmt::Debug for RdfStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RdfStore")
            .field("location", &self.engine.location)
            .field("revision", &self.engine.graph_revision())
            .finish_non_exhaustive()
    }
}

impl RdfStore {
    /// Open the Talk store and seed only the user role.
    pub fn open(path: &Path) -> Result<Self, TalkError> {
        let engine = GraphEngine::open(path)?;
        let store = Self {
            engine,
            write_lock: Mutex::new(()),
            ids: Mutex::new(ulid::Generator::new()),
            fail_next_commit: AtomicBool::new(false),
        };
        store.bootstrap()?;
        Ok(store)
    }

    /// In-memory store for tests.
    pub fn in_memory() -> Result<Self, TalkError> {
        let engine = GraphEngine::in_memory()?;
        let store = Self {
            engine,
            write_lock: Mutex::new(()),
            ids: Mutex::new(ulid::Generator::new()),
            fail_next_commit: AtomicBool::new(false),
        };
        store.bootstrap()?;
        Ok(store)
    }

    fn bootstrap(&self) -> Result<(), TalkError> {
        let quad = make_quad(
            PERSON_USER,
            ROLE_PRED,
            Term::string("primary-user"),
            graphs::USER,
        )?;
        self.engine.insert_into(graphs::USER, &[quad])?;
        Ok(())
    }

    pub(crate) fn lock(&self) -> Result<std::sync::MutexGuard<'_, ()>, TalkError> {
        self.write_lock
            .lock()
            .map_err(|_| TalkError::Rdf("write lock is poisoned".into()))
    }

    /// Access the raw cubecast store for graphs outside the mm-graph allowlist.
    pub(crate) fn raw_store(&self) -> &Arc<dyn cubecast::core::rdf::RdfStore> {
        self.engine.store()
    }

    /// Arm one injected commit failure for the next transactional write.
    pub fn fail_next_commit(&self) {
        self.fail_next_commit.store(true, Ordering::SeqCst);
    }

    fn take_commit_failure(&self) -> bool {
        self.fail_next_commit.swap(false, Ordering::SeqCst)
    }

    pub(crate) fn read_legacy_user_name(&self) -> Result<Option<String>, TalkError> {
        let quads = self.read_graph(graphs::USER)?;
        let mut names: Vec<String> = quads
            .iter()
            .filter(|quad| {
                term_iri(&quad.subject).as_deref() == Some(PERSON_USER)
                    && quad.predicate.to_string() == NAME_PRED
            })
            .filter_map(|quad| term_literal(&quad.object))
            .collect();
        names.sort();
        names.dedup();
        Ok(names.into_iter().next())
    }

    pub(crate) fn legacy_user_name_quads(&self) -> Result<Vec<Quad>, TalkError> {
        let pattern = QuadPattern::new()
            .with_subject(Term::Iri(iri(PERSON_USER)?))
            .with_predicate(iri(NAME_PRED)?)
            .with_graph(GraphName::Iri(iri(graphs::USER)?));
        self.engine
            .store()
            .get(pattern)
            .map_err(|error| TalkError::Rdf(error.to_string()))
    }

    pub(crate) fn legacy_user_name_quad(&self, name: &str) -> Result<Quad, TalkError> {
        make_quad(PERSON_USER, NAME_PRED, Term::string(name), graphs::USER)
    }

    /// Apply deletes then inserts under the caller-held write lock. Old quads
    /// for every affected subject are restored if any write fails.
    pub(crate) fn apply_quads_transactional_locked(
        &self,
        deletes: &[Quad],
        inserts: &[Quad],
    ) -> Result<(), TalkError> {
        if deletes.is_empty() && inserts.is_empty() {
            return Ok(());
        }
        let raw = self.engine.store();
        let mut subjects: BTreeSet<Term> = BTreeSet::new();
        for quad in deletes.iter().chain(inserts.iter()) {
            subjects.insert(quad.subject.clone());
        }
        let mut old = Vec::new();
        for subject in &subjects {
            let pattern = QuadPattern::new().with_subject(subject.clone());
            old.extend(
                raw.get(pattern)
                    .map_err(|error| TalkError::Rdf(error.to_string()))?,
            );
        }

        let write_result: Result<(), TalkError> = (|| {
            if !deletes.is_empty() {
                raw.delete(deletes)
                    .map_err(|error| TalkError::Rdf(error.to_string()))?;
            }
            if inserts.is_empty() {
                if self.take_commit_failure() {
                    return Err(TalkError::Rdf("injected RDF commit failure".into()));
                }
            } else {
                let split = inserts.len() / 2;
                if split > 0 {
                    raw.insert(&inserts[..split])
                        .map_err(|error| TalkError::Rdf(error.to_string()))?;
                }
                if self.take_commit_failure() {
                    return Err(TalkError::Rdf("injected RDF commit failure".into()));
                }
                raw.insert(&inserts[split..])
                    .map_err(|error| TalkError::Rdf(error.to_string()))?;
            }
            Ok(())
        })();

        match write_result {
            Ok(()) => {
                self.engine.bump_revision();
                Ok(())
            }
            Err(error) => {
                let rollback: Result<(), TalkError> = (|| {
                    let mut current = Vec::new();
                    for subject in &subjects {
                        let pattern = QuadPattern::new().with_subject(subject.clone());
                        current.extend(
                            raw.get(pattern)
                                .map_err(|error| TalkError::Rdf(error.to_string()))?,
                        );
                    }
                    if !current.is_empty() {
                        raw.delete(&current)
                            .map_err(|error| TalkError::Rdf(error.to_string()))?;
                    }
                    if !old.is_empty() {
                        raw.insert(&old)
                            .map_err(|error| TalkError::Rdf(error.to_string()))?;
                    }
                    Ok(())
                })();
                let _ = rollback;
                Err(error)
            }
        }
    }

    /// Public transactional helper: takes the write lock, then applies quads.
    pub fn apply_quads_transactional(
        &self,
        deletes: &[Quad],
        inserts: &[Quad],
    ) -> Result<(), TalkError> {
        let _guard = self.lock()?;
        self.apply_quads_transactional_locked(deletes, inserts)
    }

    fn next_id(&self) -> String {
        let mut generator = self
            .ids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let id: Ulid = generator
            .generate()
            .unwrap_or_else(|_| Ulid::from_datetime(std::time::SystemTime::now()));
        id.to_string().to_ascii_lowercase()
    }

    fn read_graph(&self, graph: &str) -> Result<Vec<Quad>, TalkError> {
        self.engine
            .read_graph(graph)
            .map_err(|error| TalkError::Rdf(error.to_string()))
    }

    fn parse_messages(
        &self,
        quads: &[Quad],
        session_filter: Option<&str>,
    ) -> Result<Vec<StoredMessage>, TalkError> {
        use std::collections::{BTreeMap, BTreeSet};

        let mut message_subjects = BTreeSet::new();
        for quad in quads {
            if quad.predicate.to_string() == RDF_TYPE
                && term_iri(&quad.object).as_deref() == Some(TALK_MESSAGE_TYPE)
            {
                message_subjects.insert(quad.subject.to_string());
            }
        }

        #[derive(Default)]
        struct Parts {
            session: Option<String>,
            role: Option<String>,
            content: Option<String>,
            seq: Option<u64>,
            tool_call_id: Option<String>,
            tool_name: Option<String>,
        }

        let mut parts: BTreeMap<String, Parts> = BTreeMap::new();
        for subject in &message_subjects {
            parts.entry(subject.clone()).or_default();
        }
        for quad in quads {
            let subject = quad.subject.to_string();
            let Some(entry) = parts.get_mut(&subject) else {
                continue;
            };
            let predicate = quad.predicate.to_string();
            if predicate == IN_SESSION {
                entry.session = term_iri(&quad.object);
            } else if predicate == ROLE {
                entry.role = term_literal(&quad.object);
            } else if predicate == CONTENT {
                entry.content = term_literal(&quad.object);
            } else if predicate == SEQ {
                entry.seq = term_literal(&quad.object).and_then(|text| text.parse().ok());
            } else if predicate == TOOL_CALL_ID {
                entry.tool_call_id = term_literal(&quad.object);
            } else if predicate == TOOL_NAME {
                entry.tool_name = term_literal(&quad.object);
            }
        }

        let wanted_session = session_filter.map(session_iri).transpose()?;
        let mut messages = Vec::new();
        for (subject, entry) in parts {
            let Some(session) = entry.session else {
                continue;
            };
            if let Some(wanted) = &wanted_session {
                if &session != wanted {
                    continue;
                }
            }
            let session_id = session
                .strip_prefix(TALK_SESSION_PREFIX)
                .unwrap_or(&session)
                .to_string();
            let id = subject
                .strip_prefix(TALK_MESSAGE_PREFIX)
                .unwrap_or(&subject)
                .to_string();
            messages.push(StoredMessage {
                id,
                session_id,
                role: entry.role.unwrap_or_default(),
                content: entry.content.unwrap_or_default(),
                seq: entry.seq.unwrap_or(0),
                tool_call_id: entry.tool_call_id,
                tool_name: entry.tool_name,
            });
        }
        messages.sort_by(|left, right| left.seq.cmp(&right.seq).then(left.id.cmp(&right.id)));
        Ok(messages)
    }
}

impl IdentityService for RdfStore {
    fn read_name(&self) -> Result<Option<String>, TalkError> {
        self.read_legacy_user_name()
    }

    fn write_name(&self, name: &str) -> Result<(), TalkError> {
        let trimmed = name.trim();
        validate_name(trimmed)?;
        let _guard = self.lock()?;
        let subject = Term::Iri(iri(PERSON_USER)?);
        let predicate = iri(NAME_PRED)?;
        let graph = GraphName::Iri(iri(graphs::USER)?);
        let pattern = QuadPattern::new()
            .with_subject(subject.clone())
            .with_predicate(predicate.clone())
            .with_graph(graph.clone());
        let old = self
            .engine
            .store()
            .get(pattern)
            .map_err(|error| TalkError::Rdf(error.to_string()))?;
        if !old.is_empty() {
            self.engine
                .store()
                .delete(&old)
                .map_err(|error| TalkError::Rdf(error.to_string()))?;
        }
        let quad = Quad {
            subject,
            predicate,
            object: Term::string(trimmed),
            graph,
        };
        if let Err(error) = self.engine.insert_into(graphs::USER, &[quad]) {
            if !old.is_empty() {
                let _ = self.engine.store().insert(&old);
                let _ = self.engine.bump_revision();
            }
            return Err(error.into());
        }
        Ok(())
    }

    fn profile_turtle(&self) -> Result<String, TalkError> {
        let quads = self.read_graph(graphs::USER)?;
        let mut lines: Vec<String> = quads
            .iter()
            .filter(|quad| term_iri(&quad.subject).as_deref() == Some(PERSON_USER))
            .map(|quad| {
                format!(
                    "<{}> <{}> {} .",
                    PERSON_USER,
                    quad.predicate,
                    term_turtle(&quad.object)
                )
            })
            .collect();
        lines.sort();
        let mut out = lines.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        Ok(out)
    }

    fn graph_revision(&self) -> u64 {
        self.engine.graph_revision()
    }
}

impl ConversationHistory for RdfStore {
    fn create_session(&self) -> Result<String, TalkError> {
        let _guard = self.lock()?;
        let id = self.next_id();
        let session = session_iri(&id)?;
        let quads = [
            make_quad(&session, RDF_TYPE, Term::Iri(iri(TALK_SESSION_TYPE)?), graphs::AGENT)?,
        ];
        self.engine.insert_into(graphs::AGENT, &quads)?;
        Ok(id)
    }

    fn ensure_session(&self, session_id: &str) -> Result<(), TalkError> {
        let _guard = self.lock()?;
        if self.session_exists(session_id)? {
            return Ok(());
        }
        let session = session_iri(session_id)?;
        let quads = [
            make_quad(&session, RDF_TYPE, Term::Iri(iri(TALK_SESSION_TYPE)?), graphs::AGENT)?,
        ];
        self.engine.insert_into(graphs::AGENT, &quads)?;
        Ok(())
    }

    fn session_exists(&self, session_id: &str) -> Result<bool, TalkError> {
        let session_iri = session_iri(session_id)?;
        let quads = self.read_graph(graphs::AGENT)?;
        Ok(quads.iter().any(|quad| {
            term_iri(&quad.subject).as_deref() == Some(session_iri.as_str())
                && quad.predicate.to_string() == RDF_TYPE
                && term_iri(&quad.object).as_deref() == Some(TALK_SESSION_TYPE)
        }))
    }

    fn append_message(
        &self,
        session_id: &str,
        role: &str,
        content: &str,
        tool_call_id: Option<&str>,
        tool_name: Option<&str>,
    ) -> Result<StoredMessage, TalkError> {
        if !matches!(role, "user" | "assistant" | "tool") {
            return Err(TalkError::Runtime(format!("bad message role: {role}")));
        }
        let _guard = self.lock()?;
        if !self.session_exists(session_id)? {
            return Err(TalkError::NotFound(format!("session {session_id}")));
        }
        let quads = self.read_graph(graphs::AGENT)?;
        let existing = self.parse_messages(&quads, Some(session_id))?;
        let seq = existing.iter().map(|message| message.seq).max().unwrap_or(0) + 1;

        let id = self.next_id();
        let session = session_iri(session_id)?;
        let message = format!("{TALK_MESSAGE_PREFIX}{id}");
        let mut batch = vec![
            make_quad(&message, RDF_TYPE, Term::Iri(iri(TALK_MESSAGE_TYPE)?), graphs::AGENT)?,
            make_quad(&message, IN_SESSION, Term::Iri(iri(&session)?), graphs::AGENT)?,
            make_quad(&message, ROLE, Term::string(role), graphs::AGENT)?,
            make_quad(&message, CONTENT, Term::string(content), graphs::AGENT)?,
            make_quad(&message, SEQ, Term::string(seq.to_string()), graphs::AGENT)?,
        ];
        if let Some(call_id) = tool_call_id {
            batch.push(make_quad(&message, TOOL_CALL_ID, Term::string(call_id), graphs::AGENT)?);
        }
        if let Some(name) = tool_name {
            batch.push(make_quad(&message, TOOL_NAME, Term::string(name), graphs::AGENT)?);
        }
        self.engine.insert_into(graphs::AGENT, &batch)?;

        Ok(StoredMessage {
            id,
            session_id: session_id.to_string(),
            role: role.to_string(),
            content: content.to_string(),
            seq,
            tool_call_id: tool_call_id.map(str::to_string),
            tool_name: tool_name.map(str::to_string),
        })
    }

    fn recent_messages(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, TalkError> {
        if !self.session_exists(session_id)? {
            return Err(TalkError::NotFound(format!("session {session_id}")));
        }
        let quads = self.read_graph(graphs::AGENT)?;
        let messages = self.parse_messages(&quads, Some(session_id))?;
        let skip = messages.len().saturating_sub(limit);
        Ok(messages.into_iter().skip(skip).collect())
    }

    fn list_sessions(&self) -> Result<Vec<String>, TalkError> {
        let quads = self.read_graph(graphs::AGENT)?;
        let mut ids: Vec<String> = quads
            .iter()
            .filter(|quad| {
                quad.predicate.to_string() == RDF_TYPE
                    && term_iri(&quad.object).as_deref() == Some(TALK_SESSION_TYPE)
            })
            .filter_map(|quad| {
                term_iri(&quad.subject)
                    .and_then(|iri| iri.strip_prefix(TALK_SESSION_PREFIX).map(str::to_string))
            })
            .collect();
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    fn read_transcript_turtle(&self, session_id: &str) -> Result<String, TalkError> {
        if !self.session_exists(session_id)? {
            return Err(TalkError::NotFound(format!("session {session_id}")));
        }
        let quads = self.read_graph(graphs::AGENT)?;
        let messages = self.parse_messages(&quads, Some(session_id))?;
        let session = session_iri(session_id)?;
        let mut out = String::new();
        for message in messages {
            let subject = format!("{TALK_MESSAGE_PREFIX}{}", message.id);
            out.push_str(&format!("<{subject}> a <{TALK_MESSAGE_TYPE}> ;\n"));
            out.push_str(&format!("  <{IN_SESSION}> <{session}> ;\n"));
            out.push_str(&format!(
                "  <{ROLE}> {} ;\n",
                turtle_literal(&message.role)
            ));
            out.push_str(&format!(
                "  <{CONTENT}> {} ;\n",
                turtle_literal(&message.content)
            ));
            out.push_str(&format!(
                "  <{SEQ}> {}",
                turtle_literal(&message.seq.to_string())
            ));
            if let Some(call_id) = &message.tool_call_id {
                out.push_str(&format!(" ;\n  <{TOOL_CALL_ID}> {}", turtle_literal(call_id)));
            }
            if let Some(name) = &message.tool_name {
                out.push_str(&format!(" ;\n  <{TOOL_NAME}> {}", turtle_literal(name)));
            }
            out.push_str(" .\n");
        }
        Ok(out)
    }
}

fn validate_name(trimmed: &str) -> Result<(), TalkError> {
    if trimmed.is_empty() {
        return Err(TalkError::InvalidName("name must not be empty".into()));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(TalkError::InvalidName(
            "name must not contain control characters".into(),
        ));
    }
    if trimmed.chars().count() > 80 {
        return Err(TalkError::InvalidName(
            "name must not be longer than 80 characters".into(),
        ));
    }
    Ok(())
}

fn iri(value: &str) -> Result<Id, TalkError> {
    Id::new(value).map_err(|error| TalkError::Rdf(format!("bad IRI {value:?}: {error}")))
}

fn make_quad(
    subject: &str,
    predicate: &str,
    object: Term,
    graph: &str,
) -> Result<Quad, TalkError> {
    Ok(Quad {
        subject: Term::Iri(iri(subject)?),
        predicate: iri(predicate)?,
        object,
        graph: GraphName::Iri(iri(graph)?),
    })
}

fn session_iri(session_id: &str) -> Result<String, TalkError> {
    if session_id.trim().is_empty() {
        return Err(TalkError::Runtime("session id must not be empty".into()));
    }
    Ok(format!("{TALK_SESSION_PREFIX}{session_id}"))
}

fn term_iri(term: &Term) -> Option<String> {
    match term {
        Term::Iri(id) => Some(id.to_string()),
        _ => None,
    }
}

fn term_literal(term: &Term) -> Option<String> {
    match term {
        Term::Literal(literal) => Some(literal.value.clone()),
        _ => None,
    }
}

fn term_turtle(term: &Term) -> String {
    match term {
        Term::Iri(id) => format!("<{id}>"),
        Term::Literal(literal) => turtle_literal(&literal.value),
        _ => term.to_string(),
    }
}

fn turtle_literal(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            ch => escaped.push(ch),
        }
    }
    escaped.push('"');
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_store_seeds_only_user_role_and_empty_name() {
        let store = RdfStore::in_memory().unwrap();
        assert_eq!(store.read_name().unwrap(), None);
        let quads = store.read_graph(graphs::USER).unwrap();
        assert_eq!(quads.len(), 1);
        assert_eq!(quads[0].predicate.to_string(), ROLE_PRED);
        let profile = store.profile_turtle().unwrap();
        assert!(profile.contains(&format!("<{PERSON_USER}> <{ROLE_PRED}> \"primary-user\" .")));
        assert!(!profile.contains(NAME_PRED));
    }

    #[test]
    fn name_persists_after_reopen_and_profile_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graph");
        {
            let store = RdfStore::open(&path).unwrap();
            store.write_name("Ada").unwrap();
            assert_eq!(store.read_name().unwrap().as_deref(), Some("Ada"));
            let profile = store.profile_turtle().unwrap();
            assert!(
                profile.contains(&format!("<{PERSON_USER}> <{NAME_PRED}> \"Ada\" .")),
                "{profile}"
            );
        }
        let reopened = RdfStore::open(&path).unwrap();
        assert_eq!(reopened.read_name().unwrap().as_deref(), Some("Ada"));
    }

    #[test]
    fn name_write_replaces_old_value() {
        let store = RdfStore::in_memory().unwrap();
        store.write_name("Ada").unwrap();
        store.write_name("Grace").unwrap();
        assert_eq!(store.read_name().unwrap().as_deref(), Some("Grace"));
        let quads = store.read_graph(graphs::USER).unwrap();
        let name_count = quads
            .iter()
            .filter(|quad| quad.predicate.to_string() == NAME_PRED)
            .count();
        assert_eq!(name_count, 1);
    }

    #[test]
    fn bad_names_are_rejected_and_old_value_kept() {
        let store = RdfStore::in_memory().unwrap();
        store.write_name("Ada").unwrap();
        for bad in ["", "   ", "a\nb", &"x".repeat(81)] {
            assert!(matches!(store.write_name(bad), Err(TalkError::InvalidName(_))));
        }
        assert_eq!(store.read_name().unwrap().as_deref(), Some("Ada"));
    }

    #[test]
    fn sessions_and_messages_round_trip_in_seq_order() {
        let store = RdfStore::in_memory().unwrap();
        let session = store.create_session().unwrap();
        let first = store
            .append_message(&session, "user", "My name is Ada.", None, None)
            .unwrap();
        let second = store
            .append_message(&session, "assistant", "Saved.", None, None)
            .unwrap();
        assert_eq!((first.seq, second.seq), (1, 2));
        assert_eq!(store.list_sessions().unwrap(), vec![session.clone()]);
        let recent = store.recent_messages(&session, 10).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].content, "My name is Ada.");
        let transcript = store.read_transcript_turtle(&session).unwrap();
        assert!(transcript.contains("<urn:mm:talk:content> \"Saved.\""));
        assert!(store.list_sessions().unwrap().contains(&session));
    }

    #[test]
    fn unknown_session_is_not_found() {
        let store = RdfStore::in_memory().unwrap();
        assert!(matches!(
            store.recent_messages("missing", 5),
            Err(TalkError::NotFound(_))
        ));
        assert!(matches!(
            store.append_message("missing", "user", "hi", None, None),
            Err(TalkError::NotFound(_))
        ));
    }
}
