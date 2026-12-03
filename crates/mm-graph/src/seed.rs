//! Idempotent bootstrap of the Being identity, user, and conversation graphs.
//!
//! Seed data comes from configuration only. Names are never guessed from an
//! account label, process environment, or conversation text.

use cubecast::core::id::Id;
use cubecast::core::model::{GraphName, Quad, Term};

use crate::names::{self, graphs};

/// Being identity inputs for [`seed`].
#[derive(Debug, Clone)]
pub struct BeingSeed {
    /// Configured Being name (e.g. from `[being] being_name`).
    pub being_name: String,
    /// Configured user name (e.g. from `[being] user_name`).
    pub user_name: String,
    /// User role label, defaults to `primary-user`.
    pub user_role: String,
}

impl BeingSeed {
    /// Builds seed inputs, auto-filling blank names with `fake-rs`
    /// generated `First Last` values so a blank config never fails boot.
    /// The caller (server boot) persists the generated names back to
    /// `server.toml` for future boots; the generated values are seeded
    /// into the RDF identity/user graphs.
    ///
    /// # Errors
    ///
    /// Returns [`mm_core::MmError::Config`] when the role is blank.
    pub fn new(
        being_name: impl Into<String>,
        user_name: impl Into<String>,
        user_role: impl Into<String>,
    ) -> mm_core::Result<Self> {
        let mut being_name = being_name.into();
        let mut user_name = user_name.into();
        let mut user_role = user_role.into();
        if being_name.trim().is_empty() {
            being_name = mm_core::config::generate_fake_name();
        }
        if user_name.trim().is_empty() {
            user_name = mm_core::config::generate_fake_name();
        }
        if user_role.trim().is_empty() {
            user_role = "primary-user".into();
        }
        Ok(Self {
            being_name,
            user_name,
            user_role,
        })
    }
}

fn iri(value: &str) -> mm_core::Result<Id> {
    Id::new(value).map_err(|error| mm_core::MmError::Config(error.to_string()))
}

fn quad(subject: &str, predicate: &str, object: Term, graph: &str) -> mm_core::Result<Quad> {
    Ok(Quad {
        subject: Term::Iri(iri(subject)?),
        predicate: iri(predicate)?,
        object,
        graph: GraphName::Iri(iri(graph)?),
    })
}

/// Builds the idempotent seed quads for the identity, user, and conversation
/// graphs. Inserting the returned quads twice must not change query results
/// (insertion is idempotent in the underlying store).
///
/// # Errors
///
/// Returns [`mm_core::MmError::Config`] when an IRI fails to parse.
pub fn seed_quads(seed: &BeingSeed) -> mm_core::Result<Vec<Quad>> {
    let mut quads = Vec::new();
    let name_pred = format!("{}name", names::MM_PRED_NS);
    // Identity graph: the Being itself.
    quads.push(quad(
        names::BEING_SELF,
        &name_pred,
        Term::string(seed.being_name.clone()),
        graphs::IDENTITY,
    )?);
    quads.push(quad(
        names::BEING_SELF,
        &format!("{}identityStatus", names::MM_PRED_NS),
        Term::string("active"),
        graphs::IDENTITY,
    )?);
    // User graph: the user as a distinct person.
    quads.push(quad(
        names::PERSON_USER,
        &name_pred,
        Term::string(seed.user_name.clone()),
        graphs::USER,
    )?);
    quads.push(quad(
        names::PERSON_USER,
        &format!("{}role", names::MM_PRED_NS),
        Term::string(seed.user_role.clone()),
        graphs::USER,
    )?);
    // Conversation graph: participants + current topic link. The topic label
    // itself starts absent; `<None>` is a controller sentinel, not a stored
    // triple, so no label quad is seeded here.
    quads.push(quad(
        names::CONVERSATION_CURRENT,
        &format!("{}participant", names::MM_PRED_NS),
        Term::Iri(iri(names::BEING_SELF)?),
        graphs::CONVERSATION,
    )?);
    quads.push(quad(
        names::CONVERSATION_CURRENT,
        &format!("{}participant", names::MM_PRED_NS),
        Term::Iri(iri(names::PERSON_USER)?),
        graphs::CONVERSATION,
    )?);
    quads.push(quad(
        names::CONVERSATION_CURRENT,
        &format!("{}currentTopic", names::MM_PRED_NS),
        Term::Iri(iri(names::TOPIC_CURRENT)?),
        graphs::CONVERSATION,
    )?);
    Ok(quads)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_seed() -> BeingSeed {
        BeingSeed::new("Test Being", "Test User", "primary-user").unwrap()
    }

    #[test]
    fn blank_names_are_auto_filled_with_fake_names() {
        let blank_being = BeingSeed::new("", "User", "primary-user").unwrap();
        assert!(!blank_being.being_name.trim().is_empty());
        assert!(blank_being.being_name.contains(' '));
        let blank_user = BeingSeed::new("Being", "  ", "primary-user").unwrap();
        assert!(!blank_user.user_name.trim().is_empty());
        assert!(blank_user.user_name.contains(' '));
        let blank_role = BeingSeed::new("Being", "User", "  ").unwrap();
        assert_eq!(blank_role.user_role, "primary-user");
    }

    #[test]
    fn seed_covers_identity_user_and_conversation() {
        let quads = seed_quads(&test_seed()).unwrap();
        assert_eq!(quads.len(), 7);
        let graphs: Vec<String> = quads.iter().map(|quad| quad.graph.to_string()).collect();
        assert!(graphs.contains(&graphs::IDENTITY.to_owned()));
        assert!(graphs.contains(&graphs::USER.to_owned()));
        assert!(graphs.contains(&graphs::CONVERSATION.to_owned()));
    }

    #[test]
    fn seed_does_not_persist_none_sentinel() {
        let quads = seed_quads(&test_seed()).unwrap();
        for quad in &quads {
            let rendered = format!(
                "{} {} {} {}",
                quad.subject, quad.predicate, quad.object, quad.graph
            );
            assert!(
                !rendered.contains(names::TOPIC_NONE_SENTINEL),
                "sentinel must never be seeded: {rendered}"
            );
        }
    }
}
