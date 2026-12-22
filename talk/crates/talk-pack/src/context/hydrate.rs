//! Rebuild an Ogham conversation from the RDF session transcript.

use ::ogham::Message;

use crate::context::ogham;
use crate::error::TalkError;
use crate::runtime::{ConversationHistory, StoredMessage};

/// Read every stored message for one session in order.
pub fn transcript_messages(
    history: &dyn ConversationHistory,
    session_id: &str,
) -> Result<Vec<StoredMessage>, TalkError> {
    history.recent_messages(session_id, usize::MAX)
}

/// Convert the RDF transcript into Ogham messages.
pub fn hydrate_messages(
    history: &dyn ConversationHistory,
    session_id: &str,
) -> Result<Vec<Message>, TalkError> {
    let stored = transcript_messages(history, session_id)?;
    Ok(stored.iter().map(ogham::from_stored).collect())
}

/// True when the transcript has a message with the same role and content at
/// the tail. Used to keep repeated hydration idempotent.
#[must_use]
pub fn same_tail(messages: &[Message], candidate: &Message) -> bool {
    messages.last().is_some_and(|last| {
        last.role == candidate.role && last.content == candidate.content
    })
}
