//! Prompt compilation: validated stable template, policy blocks, dynamic
//! overlay, and turn assembly.

pub mod cache;
pub mod compiler;
pub mod policy;
pub mod template;

use std::sync::Arc;

use mm_llm::{Message, ProviderToolCall};

use crate::error::TalkError;
use crate::prompt::compiler::{compile, compile_with_frames};
use crate::runtime::{
    ContextManage, ConversationHistory, DataSnapshot, DataStore, FramesManage, PromptAssemble,
    PromptMessage,
};

pub use cache::{changed_sections, stable_hash};
pub use compiler::{compile as compile_prompt, compile_with_frames as compile_prompt_with_frames, CompiledPrompt};
pub use template::{PromptTemplate, REQUIRED_SECTIONS};

/// Builds model messages for one turn with a two-layer prompt.
pub struct PromptService {
    history: Arc<dyn ConversationHistory>,
    data: Option<Arc<dyn DataStore>>,
    context: Option<Arc<dyn ContextManage>>,
    frames: Option<Arc<dyn FramesManage>>,
    template: PromptTemplate,
    max_history_messages: usize,
    max_history_chars: usize,
}

impl PromptService {
    #[must_use]
    pub fn new(
        history: Arc<dyn ConversationHistory>,
        data: Option<Arc<dyn DataStore>>,
        template: PromptTemplate,
        max_history_messages: usize,
        max_history_chars: usize,
    ) -> Self {
        Self {
            history,
            data,
            context: None,
            frames: None,
            template,
            max_history_messages,
            max_history_chars,
        }
    }

    /// Attach the Ogham context face. With context enabled, conversation
    /// history comes from the context service instead of legacy trimming.
    #[must_use]
    pub fn with_context(mut self, context: Arc<dyn ContextManage>) -> Self {
        self.context = Some(context);
        self
    }

    /// Attach the frame face so the active frame and suspended stack appear
    /// in the dynamic overlay.
    #[must_use]
    pub fn with_frames(mut self, frames: Arc<dyn FramesManage>) -> Self {
        self.frames = Some(frames);
        self
    }

    /// Compile the current stable layer and dynamic overlay without frames.
    #[must_use]
    pub fn compile(&self) -> CompiledPrompt {
        let snapshot = self
            .data
            .as_ref()
            .and_then(|store| store.snapshot().ok())
            .unwrap_or_else(empty_snapshot);
        compile(&self.template, Some(&snapshot))
    }

    /// Compile the stable layer and dynamic overlay with frame state for one
    /// session. The stable prefix never includes frame values.
    #[must_use]
    pub fn compile_for(&self, session_id: &str) -> CompiledPrompt {
        let snapshot = self
            .data
            .as_ref()
            .and_then(|store| store.snapshot().ok())
            .unwrap_or_else(empty_snapshot);
        let Some(frames) = &self.frames else {
            return compile(&self.template, Some(&snapshot));
        };
        let active = frames.active_frame(session_id).ok().flatten();
        let suspended = frames.suspended_frames(session_id).unwrap_or_default();
        compile_with_frames(&self.template, Some(&snapshot), active.as_ref(), &suspended)
    }

    fn assemble_messages(
        &self,
        session_id: &str,
        recent: Vec<PromptMessage>,
        user_message: &str,
    ) -> Vec<Message> {
        let mut recent: Vec<PromptMessage> = recent
            .into_iter()
            .filter(|message| keep_in_history(message))
            .collect();
        if recent.len() > self.max_history_messages {
            recent = recent.split_off(recent.len() - self.max_history_messages);
        }

        let mut total_chars: usize = recent
            .iter()
            .map(|message| message.content.chars().count())
            .sum();
        let mut drop_count = 0usize;
        while total_chars > self.max_history_chars && drop_count < recent.len() {
            total_chars -= recent[drop_count].content.chars().count();
            drop_count += 1;
        }

        let compiled = self.compile_for(session_id);
        let mut messages = vec![Message::system(compiled.stable)];
        for message in recent.into_iter().skip(drop_count) {
            if message.role == "assistant" {
                messages.push(Message::assistant(message.content));
            } else {
                messages.push(Message::user(message.content));
            }
        }
        // The dynamic overlay is a separate system message immediately before
        // the current user message. It is never stored as history.
        messages.push(Message::system(compiled.dynamic));
        messages.push(Message::user(user_message));
        messages
    }

    fn assemble_from_context(
        &self,
        frames_session_id: &str,
        context_key: &str,
        append_user: Option<&str>,
    ) -> Result<Vec<Message>, TalkError> {
        let context = self
            .context
            .as_ref()
            .ok_or_else(|| TalkError::Context("context face is not attached".into()))?;
        let mut recent = context.messages(context_key)?;
        if let Some(user_message) = append_user {
            let already_present = recent.last().is_some_and(|message| {
                message.role == "user" && message.content == user_message
            });
            if !already_present {
                recent.push(PromptMessage::new("user", user_message));
            }
        }

        let compiled = self.compile_for(frames_session_id);
        let mut body = render_context_messages(&recent);
        // The dynamic overlay goes immediately before the last user message.
        let insert_at = body
            .iter()
            .rposition(|message| message.role == mm_llm::Role::User)
            .unwrap_or(body.len());
        body.insert(insert_at, Message::system(compiled.dynamic));
        let mut messages = Vec::with_capacity(body.len() + 1);
        messages.push(Message::system(compiled.stable));
        messages.extend(body);
        Ok(messages)
    }
}

fn render_context_messages(messages: &[PromptMessage]) -> Vec<Message> {
    let mut out = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        match message.role.as_str() {
            "system" => out.push(Message::system(message.content.clone())),
            "user" => out.push(Message::user(message.content.clone())),
            "assistant" => {
                let mut calls = Vec::new();
                let mut next = index + 1;
                while next < messages.len() && messages[next].role == "tool" {
                    let tool = &messages[next];
                    let id = tool
                        .tool_call_id
                        .clone()
                        .unwrap_or_else(|| format!("call-{next}"));
                    let name = tool.tool_name.clone().unwrap_or_default();
                    calls.push(ProviderToolCall {
                        id,
                        name,
                        arguments: "{}".into(),
                    });
                    next += 1;
                }
                if calls.is_empty() {
                    out.push(Message::assistant(message.content.clone()));
                } else {
                    out.push(Message::assistant_calls(message.content.clone(), calls));
                }
            }
            "tool" => {
                let id = message
                    .tool_call_id
                    .clone()
                    .unwrap_or_else(|| format!("call-{index}"));
                let name = message.tool_name.clone().unwrap_or_default();
                let preceded = index > 0
                    && matches!(messages[index - 1].role.as_str(), "assistant" | "tool");
                if !preceded {
                    out.push(Message::assistant_calls(
                        "",
                        vec![ProviderToolCall {
                            id: id.clone(),
                            name: name.clone(),
                            arguments: "{}".into(),
                        }],
                    ));
                }
                out.push(Message::tool(id, name, message.content.clone()));
            }
            _ => {}
        }
    }
    out
}

fn empty_snapshot() -> DataSnapshot {
    DataSnapshot::default()
}

fn keep_in_history(message: &PromptMessage) -> bool {
    matches!(message.role.as_str(), "user" | "assistant") && !message.content.trim().is_empty()
}

impl PromptAssemble for PromptService {
    fn assemble(&self, session_id: &str, user_message: &str) -> Result<Vec<Message>, TalkError> {
        if self.context.is_some() {
            return self.assemble_from_context(session_id, session_id, Some(user_message));
        }
        let recent = self
            .history
            .recent_messages(session_id, self.max_history_messages)?;
        Ok(self.assemble_messages(
            session_id,
            recent
                .into_iter()
                .map(|message| PromptMessage {
                    role: message.role,
                    content: message.content,
                    tool_call_id: message.tool_call_id,
                    tool_name: message.tool_name,
                })
                .collect(),
            user_message,
        ))
    }

    fn assemble_history(
        &self,
        history: &[PromptMessage],
        user_message: &str,
    ) -> Vec<Message> {
        self.assemble_messages("", history.to_vec(), user_message)
    }

    fn assemble_context(&self, session_id: &str) -> Result<Vec<Message>, TalkError> {
        if self.context.is_some() {
            return self.assemble_from_context(session_id, session_id, None);
        }
        self.assemble(session_id, "")
    }

    fn assemble_context_for(
        &self,
        session_id: &str,
        context_key: &str,
    ) -> Result<Vec<Message>, TalkError> {
        if self.context.is_some() {
            return self.assemble_from_context(session_id, context_key, None);
        }
        self.assemble(session_id, "")
    }

    fn dynamic_overlay(&self, session_id: &str) -> Option<String> {
        Some(self.compile_for(session_id).dynamic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdf::RdfStore;

    fn template() -> PromptTemplate {
        PromptTemplate::parse(
            "\
# Identity
You are {ASSISTANT_NAME}, speaking with {USER_NAME}.

# Persistent Data
Save data.

# Discovery
Use lsinfo.

# Conversational Planning
Plan.

# Delegation
Delegate.

# Tools
bash, data.
",
        )
        .unwrap()
    }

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
    fn assembly_has_stable_history_dynamic_and_user_tail() {
        let (store, session) = store_with_history();
        let prompt = PromptService::new(store, None, template(), 12, 6000);
        let messages = prompt.assemble(&session, "latest").unwrap();
        assert_eq!(messages.first().unwrap().role, mm_llm::Role::System);
        assert!(messages.first().unwrap().content.contains("You are Talk"));
        assert_eq!(messages.last().unwrap().role, mm_llm::Role::User);
        assert_eq!(messages.last().unwrap().content, "latest");
        assert_eq!(messages[messages.len() - 2].role, mm_llm::Role::System);
        assert!(messages[messages.len() - 2]
            .content
            .contains("CURRENT STATE"));
        // Tool messages never enter cross-turn prompt history.
        assert!(messages.iter().all(|m| m.role != mm_llm::Role::Tool));
        assert_eq!(messages.len(), 5);
    }

    #[test]
    fn history_limits_trim_oldest_messages() {
        let (store, session) = store_with_history();
        let prompt = PromptService::new(store, None, template(), 2, 6000);
        let messages = prompt.assemble(&session, "latest").unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[1].content, "first assistant reply");

        let (store, session) = store_with_history();
        let prompt = PromptService::new(store, None, template(), 12, 5);
        let messages = prompt.assemble(&session, "latest").unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages.last().unwrap().content, "latest");
    }
}
