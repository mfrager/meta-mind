//! Ephemeral client-history conversations for one turn.

use ::ogham::Message;

use crate::context::ogham;
use crate::runtime::PromptMessage;

/// Build the ephemeral conversation messages from client-supplied history.
/// System and developer messages are not part of conversation history.
#[must_use]
pub fn from_client_history(history: &[PromptMessage]) -> Vec<Message> {
    history
        .iter()
        .filter(|message| matches!(message.role.as_str(), "user" | "assistant" | "tool"))
        .map(|message| {
            ogham::to_ogham(
                &message.role,
                &message.content,
                message.tool_call_id.as_deref(),
                message.tool_name.as_deref(),
            )
        })
        .collect()
}
