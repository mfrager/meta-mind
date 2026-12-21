//! OpenAI Chat Completions request parser and response encoders.
//!
//! The server facade and the client adapter share these helpers so both
//! profiles use one translation.

use serde_json::{json, Map, Value};

use crate::error::{ApiError, CONTEXT_TOO_LARGE, INVALID_REQUEST};
use crate::request::{PromptMessage, MAX_HISTORY_BYTES, MAX_MESSAGE_BYTES};
use crate::result::Usage;

/// Parsed OpenAI chat request.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenAiChatRequest {
    pub model: Option<String>,
    pub stream: bool,
    pub history: Vec<PromptMessage>,
    pub user_message: String,
}

impl OpenAiChatRequest {
    /// Parse an OpenAI Chat Completions request body.
    pub fn parse(value: &Value) -> Result<Self, ApiError> {
        let object = value
            .as_object()
            .ok_or_else(|| invalid("the request body must be an object"))?;
        let model = object
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string);
        let stream = object
            .get("stream")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let messages = object
            .get("messages")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("messages must be an array"))?;
        let Some((last, previous)) = messages.split_last() else {
            return Err(invalid("messages must not be empty"));
        };
        let last_role = last
            .get("role")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("message role must be a string"))?;
        if last_role != "user" {
            return Err(invalid("the last message must have role user"));
        }
        let user_message = content_text(last, "user")?;
        if user_message.trim().is_empty() {
            return Err(invalid("the last user message must not be empty"));
        }
        if user_message.len() > MAX_MESSAGE_BYTES {
            return Err(ApiError::new(
                CONTEXT_TOO_LARGE,
                format!("the last user message exceeds {MAX_MESSAGE_BYTES} bytes"),
            ));
        }

        let mut history = Vec::new();
        let mut history_bytes = 0usize;
        for message in previous {
            let role = message
                .get("role")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("message role must be a string"))?;
            match role {
                "system" | "developer" => continue,
                "user" | "assistant" => {
                    let content = content_text(message, role)?;
                    if content.len() > MAX_MESSAGE_BYTES {
                        return Err(ApiError::new(
                            CONTEXT_TOO_LARGE,
                            format!("a {role} message exceeds {MAX_MESSAGE_BYTES} bytes"),
                        ));
                    }
                    history_bytes += content.len();
                    if history_bytes > MAX_HISTORY_BYTES {
                        return Err(ApiError::new(
                            CONTEXT_TOO_LARGE,
                            format!("history exceeds {MAX_HISTORY_BYTES} bytes"),
                        ));
                    }
                    history.push(PromptMessage {
                        role: role.to_string(),
                        content,
                    });
                }
                other => {
                    return Err(invalid(format!("unsupported message role `{other}`")));
                }
            }
        }

        Ok(Self {
            model,
            stream,
            history,
            user_message,
        })
    }
}

fn content_text(message: &Value, role: &str) -> Result<String, ApiError> {
    let content = message.get("content");
    match content {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for part in parts {
                let object = part
                    .as_object()
                    .ok_or_else(|| invalid(format!("{role} message content parts must be objects")))?;
                if object.get("type").and_then(Value::as_str) != Some("text") {
                    return Err(invalid(format!(
                        "{role} message content parts must be text"
                    )));
                }
                let text = object
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid(format!("{role} text content parts need a text field")))?;
                out.push_str(text);
            }
            Ok(out)
        }
        Some(_) => Err(invalid(format!(
            "{role} message content must be a string or text parts"
        ))),
    }
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(INVALID_REQUEST, message)
}

/// Encode one OpenAI chat completion chunk object.
#[must_use]
pub fn chat_chunk(
    turn_id: &str,
    created: u64,
    model: &str,
    delta: Value,
    finish_reason: Option<&str>,
    usage: Option<Usage>,
) -> Value {
    let mut body = Map::new();
    body.insert("id".into(), json!(format!("chatcmpl-{turn_id}")));
    body.insert("object".into(), json!("chat.completion.chunk"));
    body.insert("created".into(), json!(created));
    body.insert("model".into(), json!(model));
    body.insert(
        "choices".into(),
        json!([{
            "index": 0,
            "delta": delta,
            "finish_reason": finish_reason,
        }]),
    );
    if let Some(usage) = usage {
        body.insert("usage".into(), openai_usage(&usage));
    }
    Value::Object(body)
}

/// Encode one OpenAI chat completion object.
#[must_use]
pub fn chat_completion(
    turn_id: &str,
    created: u64,
    model: &str,
    text: &str,
    finish_reason: &str,
    usage: Option<Usage>,
) -> Value {
    let mut body = Map::new();
    body.insert("id".into(), json!(format!("chatcmpl-{turn_id}")));
    body.insert("object".into(), json!("chat.completion"));
    body.insert("created".into(), json!(created));
    body.insert("model".into(), json!(model));
    body.insert(
        "choices".into(),
        json!([{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": text,
            },
            "finish_reason": finish_reason,
        }]),
    );
    if let Some(usage) = usage {
        body.insert("usage".into(), openai_usage(&usage));
    }
    Value::Object(body)
}

fn openai_usage(usage: &Usage) -> Value {
    json!({
        "prompt_tokens": usage.input_tokens,
        "completion_tokens": usage.output_tokens,
        "total_tokens": usage.total_tokens,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_text_parts_and_skips_system_messages() {
        let request = OpenAiChatRequest::parse(&json!({
            "model": "talk",
            "stream": true,
            "messages": [
                {"role": "system", "content": "ignore"},
                {"role": "user", "content": [{"type": "text", "text": "first"}]},
                {"role": "assistant", "content": "reply"},
                {"role": "user", "content": "last"}
            ]
        }))
        .unwrap();
        assert_eq!(request.history.len(), 2);
        assert_eq!(request.user_message, "last");
        assert!(request.stream);
    }

    #[test]
    fn rejects_bad_tail_and_unsupported_roles() {
        assert_eq!(
            OpenAiChatRequest::parse(&json!({"messages": []}))
                .unwrap_err()
                .code,
            INVALID_REQUEST
        );
        assert_eq!(
            OpenAiChatRequest::parse(&json!({
                "messages": [{"role": "developer", "content": "x"}, {"role": "user", "content": "y"}]
            }))
            .unwrap()
            .user_message,
            "y"
        );
    }

    #[test]
    fn encodes_completion_objects() {
        let usage = Usage::from_counts(10, 2);
        let chunk = chat_chunk("t", 1, "talk", json!({"content": "hi"}), None, None);
        assert_eq!(chunk["choices"][0]["delta"]["content"], "hi");
        let completion = chat_completion("t", 1, "talk", "hi", "stop", Some(usage));
        assert_eq!(completion["choices"][0]["message"]["content"], "hi");
        assert_eq!(completion["usage"]["prompt_tokens"], 10);
        assert_eq!(completion["usage"]["completion_tokens"], 2);
    }
}
