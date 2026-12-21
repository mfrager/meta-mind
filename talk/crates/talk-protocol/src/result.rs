//! Canonical result, usage, and tool summary objects.

use serde::{Deserialize, Serialize};

/// Canonical token usage shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub total_tokens: u32,
}

impl Usage {
    #[must_use]
    pub fn from_counts(input_tokens: u32, output_tokens: u32) -> Self {
        Self {
            input_tokens,
            output_tokens,
            total_tokens: input_tokens.saturating_add(output_tokens),
        }
    }
}

/// One tool call summary in a complete response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSummary {
    pub call_id: String,
    pub name: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Complete response object and streaming terminal event data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnResult {
    pub request_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub model: String,
    pub created_at: String,
    pub text: String,
    pub finish_reason: String,
    pub steps: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolSummary>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_total_adds_counts() {
        let usage = Usage::from_counts(40, 2);
        assert_eq!(usage.total_tokens, 42);
    }

    #[test]
    fn optional_fields_are_omitted() {
        let result = TurnResult {
            request_id: "r".into(),
            session_id: "s".into(),
            turn_id: "t".into(),
            model: "m".into(),
            created_at: "now".into(),
            text: "hi".into(),
            finish_reason: "stop".into(),
            steps: 1,
            usage: None,
            delta_count: None,
            tools: None,
        };
        let value = serde_json::to_value(&result).unwrap();
        assert!(value.get("usage").is_none());
        assert!(value.get("delta_count").is_none());
        assert!(value.get("tools").is_none());
    }
}
