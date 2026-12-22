//! Conversions between Talk prompt messages and Ogham rich messages.

use ::ogham::{meta_keys, Message};

use crate::runtime::{PromptMessage, StoredMessage};

/// True when tool content looks like a structured failure or error text.
#[must_use]
pub fn looks_like_tool_error(content: &str) -> bool {
    let trimmed = content.trim_start();
    trimmed.starts_with("{\"ok\":false")
        || content.contains("\"ok\":false")
        || content.starts_with("error:")
        || content.starts_with("Error:")
        || content.contains("Traceback (most recent call last)")
        || content.contains("panicked at")
        || content.contains("stderr:")
}

/// Build one Ogham message and attach tool metadata.
#[must_use]
pub fn to_ogham(
    role: &str,
    content: &str,
    tool_call_id: Option<&str>,
    tool_name: Option<&str>,
) -> Message {
    let mut message = Message::new(role, content);
    if let Some(call_id) = tool_call_id {
        message
            .metadata
            .insert(meta_keys::TOOL_CALL_ID.to_string(), call_id.to_string());
    }
    if let Some(name) = tool_name {
        message
            .metadata
            .insert(meta_keys::TOOL_NAME.to_string(), name.to_string());
    }
    if role == "tool" && looks_like_tool_error(content) {
        message
            .metadata
            .insert(meta_keys::TOOL_STATUS.to_string(), "error".to_string());
        message
            .metadata
            .insert(meta_keys::AGENT_CONTENT_TYPE.to_string(), "tool_result_error".to_string());
        // Tool errors survive compaction and folding.
        message
            .metadata
            .insert(meta_keys::PINNED.to_string(), "true".to_string());
    }
    message
}

/// Convert a stored transcript message to an Ogham message.
#[must_use]
pub fn from_stored(message: &StoredMessage) -> Message {
    to_ogham(
        &message.role,
        &message.content,
        message.tool_call_id.as_deref(),
        message.tool_name.as_deref(),
    )
}

/// Convert an Ogham message back to the prompt-message shape.
#[must_use]
pub fn to_prompt(message: &Message) -> PromptMessage {
    PromptMessage {
        role: message.role.clone(),
        content: message.content.clone(),
        tool_call_id: message.metadata.get(meta_keys::TOOL_CALL_ID).cloned(),
        tool_name: message.metadata.get(meta_keys::TOOL_NAME).cloned(),
    }
}

/// Count tokens for a message list using the shared Ogham counter.
#[must_use]
pub fn count_tokens(counter: &dyn ogham::TokenCounter, messages: &[Message]) -> usize {
    counter.count_messages(messages)
}
