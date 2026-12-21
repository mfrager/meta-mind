//! Canonical request schema and validation.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ApiError, CONTEXT_TOO_LARGE, INVALID_REQUEST};
use crate::ids::is_lowercase_ulid;

pub const MAX_MESSAGE_BYTES: usize = 32 * 1024;
pub const MAX_HISTORY_BYTES: usize = 256 * 1024;

/// One history message in canonical form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptMessage {
    pub role: String,
    pub content: String,
}

/// Raw canonical request. Unknown fields are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct RawRequest {
    #[serde(default)]
    pub protocol_version: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default)]
    pub messages: Option<Vec<RawMessage>>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub generation: Option<GenerationRequest>,
    #[serde(default)]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawMessage {
    pub role: String,
    #[serde(default)]
    pub content: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct GenerationRequest {
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

/// Validated generation options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenerationOptions {
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
}

/// Either client-owned history or one server-history message.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Messages(Vec<PromptMessage>),
    Message(String),
}

impl Input {
    /// Split message input into prior history and the final user message.
    #[must_use]
    pub fn into_user_and_history(self) -> (String, Option<Vec<PromptMessage>>) {
        match self {
            Input::Message(message) => (message, None),
            Input::Messages(mut messages) => {
                let user = messages
                    .pop()
                    .map(|message| message.content)
                    .unwrap_or_default();
                (user, Some(messages))
            }
        }
    }
}

/// Validated canonical request.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedRequest {
    pub request_id: Option<String>,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub model: Option<String>,
    pub stream: bool,
    pub input: Input,
    pub generation: Option<GenerationOptions>,
    pub metadata: Option<Value>,
}

/// Validate a canonical request against the v1 contract.
pub fn validate_request(raw: &RawRequest) -> Result<ValidatedRequest, ApiError> {
    if let Some(version) = &raw.protocol_version {
        if version != "1" {
            return Err(invalid(format!(
                "unsupported protocol_version `{version}`; expected `1`"
            )));
        }
    }
    validate_optional_id("request_id", raw.request_id.as_deref())?;
    validate_optional_id("session_id", raw.session_id.as_deref())?;
    validate_optional_id("turn_id", raw.turn_id.as_deref())?;
    if let Some(model) = &raw.model {
        if model.trim().is_empty() {
            return Err(invalid("model must not be empty"));
        }
    }
    if let Some(metadata) = &raw.metadata {
        if !metadata.is_object() {
            return Err(invalid("metadata must be an object"));
        }
    }
    let generation = raw.generation.map(validate_generation).transpose()?;

    let input = match (&raw.messages, &raw.message) {
        (Some(_), Some(_)) => {
            return Err(invalid("send exactly one of `messages` or `message`"));
        }
        (None, None) => {
            return Err(invalid("send exactly one of `messages` or `message`"));
        }
        (None, Some(message)) => {
            if message.trim().is_empty() {
                return Err(invalid("message must not be empty"));
            }
            if message.len() > MAX_MESSAGE_BYTES {
                return Err(ApiError::new(
                    CONTEXT_TOO_LARGE,
                    format!("message exceeds {MAX_MESSAGE_BYTES} bytes"),
                ));
            }
            if raw.session_id.is_none() {
                return Err(invalid("session_id is required for `message` input"));
            }
            Input::Message(message.clone())
        }
        (Some(messages), None) => Input::Messages(validate_messages(messages)?),
    };

    Ok(ValidatedRequest {
        request_id: raw.request_id.clone(),
        session_id: raw.session_id.clone(),
        turn_id: raw.turn_id.clone(),
        model: raw.model.clone(),
        stream: raw.stream,
        input,
        generation,
        metadata: raw.metadata.clone(),
    })
}

fn validate_optional_id(name: &str, value: Option<&str>) -> Result<(), ApiError> {
    if let Some(value) = value {
        if !is_lowercase_ulid(value) {
            return Err(invalid(format!(
                "{name} must be a lowercase ULID"
            )));
        }
    }
    Ok(())
}

fn validate_generation(raw: GenerationRequest) -> Result<GenerationOptions, ApiError> {
    if let Some(temperature) = raw.temperature {
        if !temperature.is_finite() || !(0.0..=2.0).contains(&temperature) {
            return Err(invalid("generation.temperature must be within 0.0..=2.0"));
        }
    }
    if let Some(max_tokens) = raw.max_tokens {
        if max_tokens == 0 {
            return Err(invalid("generation.max_tokens must be above zero"));
        }
    }
    Ok(GenerationOptions {
        temperature: raw.temperature,
        max_tokens: raw.max_tokens,
    })
}

fn validate_messages(messages: &[RawMessage]) -> Result<Vec<PromptMessage>, ApiError> {
    if messages.is_empty() {
        return Err(invalid("messages must not be empty"));
    }
    if messages.last().is_some_and(|message| message.role != "user") {
        return Err(invalid("the last message must have role user"));
    }

    let mut out = Vec::with_capacity(messages.len());
    let mut total_bytes = 0usize;
    for message in messages {
        if !matches!(
            message.role.as_str(),
            "system" | "developer" | "user" | "assistant"
        ) {
            return Err(invalid(format!(
                "unsupported message role `{}`",
                message.role
            )));
        }
        let content = message
            .content
            .as_ref()
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("message content must be a string"))?;
        if content.len() > MAX_MESSAGE_BYTES {
            return Err(ApiError::new(
                CONTEXT_TOO_LARGE,
                format!("a {} message exceeds {MAX_MESSAGE_BYTES} bytes", message.role),
            ));
        }
        total_bytes += content.len();
        if total_bytes > MAX_HISTORY_BYTES {
            return Err(ApiError::new(
                CONTEXT_TOO_LARGE,
                format!("history exceeds {MAX_HISTORY_BYTES} bytes"),
            ));
        }
        out.push(PromptMessage {
            role: message.role.clone(),
            content: content.to_string(),
        });
    }
    if out
        .last()
        .is_some_and(|message| message.content.trim().is_empty())
    {
        return Err(invalid("the last user message must not be empty"));
    }
    Ok(out)
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(INVALID_REQUEST, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(value: Value) -> Result<ValidatedRequest, ApiError> {
        let raw: RawRequest = serde_json::from_value(value).unwrap();
        validate_request(&raw)
    }

    #[test]
    fn accepts_messages_and_message_forms() {
        let with_messages = parse(json!({
            "messages": [{"role": "user", "content": "hello"}]
        }))
        .unwrap();
        assert!(matches!(with_messages.input, Input::Messages(_)));

        let id = ulid::Ulid::from_datetime(std::time::SystemTime::now())
            .to_string()
            .to_ascii_lowercase();
        let with_message = parse(json!({
            "session_id": id,
            "message": "hello"
        }))
        .unwrap();
        assert!(matches!(with_message.input, Input::Message(_)));
    }

    #[test]
    fn rejects_both_or_neither_input() {
        assert_eq!(parse(json!({})).unwrap_err().code, INVALID_REQUEST);
        let id = ulid::Ulid::from_datetime(std::time::SystemTime::now())
            .to_string()
            .to_ascii_lowercase();
        assert_eq!(
            parse(json!({"session_id": id, "message": "a", "messages": [{"role": "user", "content": "b"}]}))
                .unwrap_err()
                .code,
            INVALID_REQUEST
        );
    }

    #[test]
    fn rejects_bad_messages_and_bad_ids() {
        for value in [
            json!({"messages": []}),
            json!({"messages": [{"role": "assistant", "content": "x"}]}),
            json!({"messages": [{"role": "tool", "content": "x"}]}),
            json!({"messages": [{"role": "user", "content": "   "}]}),
            json!({"messages": [{"role": "user", "content": ["x"]}]}),
            json!({"request_id": "UPPER", "messages": [{"role": "user", "content": "x"}]}),
        ] {
            assert_eq!(parse(value).unwrap_err().code, INVALID_REQUEST);
        }
    }

    #[test]
    fn rejects_oversized_input_with_context_too_large() {
        let body = parse(json!({
            "messages": [{"role": "user", "content": "x".repeat(MAX_MESSAGE_BYTES + 1)}]
        }))
        .unwrap_err();
        assert_eq!(body.code, CONTEXT_TOO_LARGE);
    }

    #[test]
    fn validates_generation_limits() {
        assert_eq!(
            parse(json!({
                "messages": [{"role": "user", "content": "x"}],
                "generation": {"temperature": 3.0}
            }))
            .unwrap_err()
            .code,
            INVALID_REQUEST
        );
        assert_eq!(
            parse(json!({
                "messages": [{"role": "user", "content": "x"}],
                "generation": {"max_tokens": 0}
            }))
            .unwrap_err()
            .code,
            INVALID_REQUEST
        );
    }

    #[test]
    fn message_input_requires_session_id() {
        assert_eq!(
            parse(json!({"message": "hello"})).unwrap_err().code,
            INVALID_REQUEST
        );
    }
}
