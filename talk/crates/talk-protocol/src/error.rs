//! Protocol error codes, retryability, HTTP status, and envelope.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const INVALID_REQUEST: &str = "invalid_request";
pub const UNAUTHORIZED: &str = "unauthorized";
pub const FORBIDDEN: &str = "forbidden";
pub const NOT_FOUND: &str = "not_found";
pub const MODEL_NOT_FOUND: &str = "model_not_found";
pub const REQUEST_CONFLICT: &str = "request_conflict";
pub const TURN_IN_PROGRESS: &str = "turn_in_progress";
pub const CONTEXT_TOO_LARGE: &str = "context_too_large";
pub const RATE_LIMITED: &str = "rate_limited";
pub const INTERNAL_ERROR: &str = "internal_error";
pub const TURN_FAILED: &str = "turn_failed";
pub const MAX_STEPS: &str = "max_steps";
pub const MAX_TOOL_CALLS: &str = "max_tool_calls";
pub const UPSTREAM_ERROR: &str = "upstream_error";
pub const UNAVAILABLE: &str = "unavailable";
pub const UPSTREAM_TIMEOUT: &str = "upstream_timeout";
pub const TIMEOUT: &str = "timeout";
pub const CANCELLED: &str = "cancelled";

/// Normalize legacy Talk error names to canonical protocol names.
#[must_use]
pub fn normalize_code(code: &str) -> &str {
    match code {
        "bad_request" => INVALID_REQUEST,
        "backend_error" | "persistence" => INTERNAL_ERROR,
        "upstream_unavailable" => UNAVAILABLE,
        other => other,
    }
}

#[must_use]
pub fn default_retryable(code: &str) -> bool {
    matches!(
        normalize_code(code),
        RATE_LIMITED | UNAVAILABLE | UPSTREAM_TIMEOUT | TIMEOUT | UPSTREAM_ERROR
    )
}

/// HTTP status for a canonical or legacy Talk error code.
#[must_use]
pub fn status_for_code(code: &str) -> u16 {
    match normalize_code(code) {
        INVALID_REQUEST => 400,
        UNAUTHORIZED => 401,
        FORBIDDEN => 403,
        NOT_FOUND | MODEL_NOT_FOUND => 404,
        REQUEST_CONFLICT | TURN_IN_PROGRESS => 409,
        CONTEXT_TOO_LARGE => 413,
        RATE_LIMITED => 429,
        INTERNAL_ERROR | TURN_FAILED | MAX_STEPS | MAX_TOOL_CALLS => 500,
        UPSTREAM_ERROR => 502,
        UNAVAILABLE => 503,
        UPSTREAM_TIMEOUT | TIMEOUT => 504,
        CANCELLED => 499,
        _ => 500,
    }
}

/// One API error body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl ApiError {
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        let code = code.into();
        let retryable = default_retryable(&code);
        Self {
            code: normalize_code(&code).to_string(),
            message: message.into(),
            retryable,
            retry_after_ms: None,
            details: None,
        }
    }

    #[must_use]
    pub fn with_retry_after(mut self, retry_after_ms: u64) -> Self {
        self.retry_after_ms = Some(retry_after_ms);
        self
    }

    #[must_use]
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    #[must_use]
    pub fn status_code(&self) -> u16 {
        status_for_code(&self.code)
    }
}

/// Common top-level error envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorEnvelope {
    pub error: ApiError,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

impl ErrorEnvelope {
    #[must_use]
    pub fn new(error: ApiError, request_id: Option<String>) -> Self {
        Self { error, request_id }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_codes_normalize_and_keep_expected_statuses() {
        assert_eq!(normalize_code("bad_request"), "invalid_request");
        assert_eq!(normalize_code("backend_error"), "internal_error");
        assert_eq!(normalize_code("persistence"), "internal_error");
        assert_eq!(normalize_code("upstream_unavailable"), "unavailable");
        assert_eq!(status_for_code("invalid_request"), 400);
        assert_eq!(status_for_code("turn_in_progress"), 409);
        assert_eq!(status_for_code("unavailable"), 503);
        assert_eq!(status_for_code("upstream_timeout"), 504);
        assert_eq!(status_for_code("cancelled"), 499);
        assert!(default_retryable("upstream_error"));
        assert!(!default_retryable("not_found"));
    }

    #[test]
    fn all_shared_codes_have_documented_status_and_retryability() {
        let cases = [
            (INVALID_REQUEST, 400, false),
            (UNAUTHORIZED, 401, false),
            (FORBIDDEN, 403, false),
            (NOT_FOUND, 404, false),
            (MODEL_NOT_FOUND, 404, false),
            (REQUEST_CONFLICT, 409, false),
            (TURN_IN_PROGRESS, 409, false),
            (CONTEXT_TOO_LARGE, 413, false),
            (RATE_LIMITED, 429, true),
            (INTERNAL_ERROR, 500, false),
            (TURN_FAILED, 500, false),
            (MAX_STEPS, 500, false),
            (MAX_TOOL_CALLS, 500, false),
            (UPSTREAM_ERROR, 502, true),
            (UNAVAILABLE, 503, true),
            (UPSTREAM_TIMEOUT, 504, true),
            (TIMEOUT, 504, true),
            (CANCELLED, 499, false),
        ];
        for (code, status, retryable) in cases {
            let error = ApiError::new(code, "message");
            assert_eq!(error.code, code);
            assert_eq!(error.status_code(), status, "{code}");
            assert_eq!(error.retryable, retryable, "{code}");
            let envelope =
                serde_json::to_value(ErrorEnvelope::new(error, Some("req".into()))).unwrap();
            assert_eq!(envelope["error"]["code"], code);
            assert_eq!(envelope["error"]["retryable"], retryable);
            assert_eq!(envelope["request_id"], "req");
        }
    }

    #[test]
    fn envelope_uses_documented_shape() {
        let error = ApiError::new("turn_in_progress", "busy")
            .with_details(serde_json::json!({"turn_id": "t"}));
        let envelope = ErrorEnvelope::new(error, Some("r".into()));
        let value = serde_json::to_value(&envelope).unwrap();
        assert_eq!(value["error"]["code"], "turn_in_progress");
        assert_eq!(value["error"]["retryable"], false);
        assert_eq!(value["error"]["details"]["turn_id"], "t");
        assert_eq!(value["request_id"], "r");
    }
}
