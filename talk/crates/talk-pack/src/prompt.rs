//! Prompt assembly: system prompt, trimmed history, and the user message.

use std::sync::Arc;

use mm_llm::Message;

use crate::error::TalkError;
use crate::runtime::{ConversationHistory, PromptAssemble, StoredMessage};

/// Builds model messages for one turn.
pub struct PromptService {
    history: Arc<dyn ConversationHistory>,
    system_prompt: String,
    max_history_messages: usize,
    max_history_chars: usize,
}

impl PromptService {
    #[must_use]
    pub fn new(
        history: Arc<dyn ConversationHistory>,
        system_prompt: impl Into<String>,
        max_history_messages: usize,
        max_history_chars: usize,
    ) -> Self {
        Self {
            history,
            system_prompt: system_prompt.into(),
            max_history_messages,
            max_history_chars,
        }
    }
}

fn keep_in_history(message: &StoredMessage) -> bool {
    matches!(message.role.as_str(), "user" | "assistant") && !message.content.trim().is_empty()
}

impl PromptAssemble for PromptService {
    fn assemble(&self, session_id: &str, user_message: &str) -> Result<Vec<Message>, TalkError> {
        let mut recent = self
            .history
            .recent_messages(session_id, self.max_history_messages)?;
        recent.retain(keep_in_history);

        let mut total_chars: usize = recent
            .iter()
            .map(|message| message.content.chars().count())
            .sum();
        let mut drop_count = 0usize;
        while total_chars > self.max_history_chars && drop_count < recent.len() {
            total_chars -= recent[drop_count].content.chars().count();
            drop_count += 1;
        }

        let mut messages = vec![Message::system(self.system_prompt.clone())];
        for message in recent.into_iter().skip(drop_count) {
            if message.role == "assistant" {
                messages.push(Message::assistant(message.content));
            } else {
                messages.push(Message::user(message.content));
            }
        }
        messages.push(Message::user(user_message));
        Ok(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdf::RdfStore;

    fn store_with_history() -> (Arc<RdfStore>, String) {
        let store = Arc::new(RdfStore::in_memory().unwrap());
        let session = store.create_session().unwrap();
        store
            .append_message(&session, "user", "first user message", None, None)
            .unwrap();
        store
            .append_message(&session, "assistant", "first assistant reply", None, None)
            .unwrap();
        store
            .append_message(&session, "tool", "{\"ok\":true}", Some("c1"), Some("bash"))
            .unwrap();
        (store, session)
    }

    #[test]
    fn assembly_has_system_history_and_user_tail() {
        let (store, session) = store_with_history();
        let prompt = PromptService::new(store, "SYSTEM", 12, 6000);
        let messages = prompt.assemble(&session, "latest").unwrap();
        assert_eq!(messages.first().unwrap().role, mm_llm::Role::System);
        assert_eq!(messages.first().unwrap().content, "SYSTEM");
        assert_eq!(messages.last().unwrap().role, mm_llm::Role::User);
        assert_eq!(messages.last().unwrap().content, "latest");
        // Tool messages never enter cross-turn prompt history.
        assert!(messages.iter().all(|m| m.role != mm_llm::Role::Tool));
        assert_eq!(messages.len(), 4);
    }

    #[test]
    fn history_limits_trim_oldest_messages() {
        let (store, session) = store_with_history();
        let prompt = PromptService::new(store, "SYSTEM", 2, 6000);
        let messages = prompt.assemble(&session, "latest").unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[1].content, "first assistant reply");

        let (store, session) = store_with_history();
        let prompt = PromptService::new(store, "SYSTEM", 12, 5);
        let messages = prompt.assemble(&session, "latest").unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages.last().unwrap().content, "latest");
    }
}
