//! Transcript serializer: provider-native message array, editable copy.
//!
//! `transcript.json` is the model-editable working copy in native message
//! format (roles, tool calls, multimodal blocks). `agentstream` keeps the
//! immutable audit; `verify` reads `evidence/` and artifact hashes, never
//! the transcript. Edits change what the next request sends and are
//! recorded as `transcript.edited` — they cannot delete audit records.

use thiserror::Error;

/// Transcript failures. Malformed edits fail with a repair hint; the audit
/// stays intact and the next turn re-sends the system prompt + remaining
/// messages.
#[derive(Debug, Error)]
pub enum TranscriptError {
    /// JSON parse failure (malformed edit).
    #[error(
        "transcript malformed: {0} (repair: restore from the last valid array; audit unchanged)"
    )]
    Malformed(String),
    /// Lossy conversion was attempted (e.g. dropping a native block).
    #[error("lossy transcript conversion rejected: {0}")]
    Lossy(String),
    /// Unknown role.
    #[error("unknown transcript role: {0}")]
    Role(String),
}

/// One content block in native format (text, tool call/result, image).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TranscriptBlock {
    /// Plain text.
    Text {
        /// Block text.
        text: String,
    },
    /// Tool call block.
    ToolCall {
        /// Tool-call id.
        id: String,
        /// Tool name.
        name: String,
        /// Raw arguments.
        arguments: serde_json::Value,
    },
    /// Tool result block.
    ToolResult {
        /// Tool-call id this answers.
        tool_call_id: String,
        /// Result payload (bounded preview + refs, never full dumps).
        output: serde_json::Value,
    },
    /// Native image block (base64 or ref; preserved verbatim).
    Image {
        /// Media type.
        media_type: String,
        /// Base64 data or artifact ref.
        data: String,
    },
}

/// One message in the provider-native array.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TranscriptMessage {
    /// `system`, `user`, `assistant`, or `tool`.
    pub role: String,
    /// Native blocks (never coerced to plain text).
    pub content: Vec<TranscriptBlock>,
}

/// Serialize the editable working copy.
pub fn serialize_transcript(messages: &[TranscriptMessage]) -> Result<String, TranscriptError> {
    serde_json::to_string_pretty(messages).map_err(|e| TranscriptError::Malformed(e.to_string()))
}

/// Deserialize the working copy, rejecting malformed or lossy input.
pub fn deserialize_transcript(text: &str) -> Result<Vec<TranscriptMessage>, TranscriptError> {
    let messages: Vec<TranscriptMessage> =
        serde_json::from_str(text).map_err(|e| TranscriptError::Malformed(e.to_string()))?;
    for message in &messages {
        match message.role.as_str() {
            "system" | "user" | "assistant" | "tool" => {}
            other => return Err(TranscriptError::Role(other.to_owned())),
        }
        // A message with zero blocks carries no native content — reject
        // rather than silently dropping the turn.
        if message.content.is_empty() {
            return Err(TranscriptError::Lossy(format!(
                "message with role `{}` has no content blocks",
                message.role
            )));
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<TranscriptMessage> {
        vec![
            TranscriptMessage {
                role: "system".into(),
                content: vec![TranscriptBlock::Text {
                    text: "You have one tool: bash.".into(),
                }],
            },
            TranscriptMessage {
                role: "user".into(),
                content: vec![TranscriptBlock::Text {
                    text: "List the workspace.".into(),
                }],
            },
            TranscriptMessage {
                role: "assistant".into(),
                content: vec![TranscriptBlock::ToolCall {
                    id: "c1".into(),
                    name: "bash".into(),
                    arguments: serde_json::json!({"command": "ls"}),
                }],
            },
            TranscriptMessage {
                role: "tool".into(),
                content: vec![TranscriptBlock::ToolResult {
                    tool_call_id: "c1".into(),
                    output: serde_json::json!({"exit_status": 0, "stdout": "task.json\n"}),
                }],
            },
            TranscriptMessage {
                role: "assistant".into(),
                content: vec![TranscriptBlock::Image {
                    media_type: "image/png".into(),
                    data: "iVBORw0KGgo=".into(),
                }],
            },
        ]
    }

    #[test]
    fn native_format_round_trip_preserves_blocks() {
        let messages = sample();
        let text = serialize_transcript(&messages).unwrap();
        let back = deserialize_transcript(&text).unwrap();
        assert_eq!(messages, back);
        // Image block survives verbatim (multimodal needs no extra tool).
        assert!(text.contains("image/png"));
    }

    #[test]
    fn malformed_edit_fails_with_repair_hint() {
        let err = deserialize_transcript("{ not json").expect_err("must fail");
        assert!(err.to_string().contains("repair"));
    }

    #[test]
    fn lossy_and_unknown_roles_rejected() {
        let empty = vec![TranscriptMessage {
            role: "user".into(),
            content: vec![],
        }];
        let text = serialize_transcript(&empty).unwrap();
        assert!(matches!(
            deserialize_transcript(&text),
            Err(TranscriptError::Lossy(_))
        ));
        let bad_role = vec![TranscriptMessage {
            role: "oracle".into(),
            content: vec![TranscriptBlock::Text { text: "hi".into() }],
        }];
        let text = serialize_transcript(&bad_role).unwrap();
        assert!(matches!(
            deserialize_transcript(&text),
            Err(TranscriptError::Role(_))
        ));
    }
}
