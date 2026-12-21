//! Canonical Talk HTTP transport: requests, SSE validation, errors, and retry rules.

use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::{Stream, StreamExt};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use talk_protocol::error::{default_retryable, CANCELLED};
use talk_protocol::event::{
    TEXT_DELTA, TOOL_FINISHED, TOOL_STARTED, TURN_CANCELLED, TURN_COMPLETED, TURN_FAILED,
    TURN_STARTED,
};
use talk_protocol::result::{TurnResult, Usage};
use talk_protocol::sse::{SseFrame, SseParser};
use talk_protocol::{ApiError, ErrorEnvelope, PromptMessage};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const COMPLETE_TIMEOUT: Duration = Duration::from_secs(120);
pub const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

static IDS: OnceLock<Mutex<ulid::Generator>> = OnceLock::new();

/// Generate a fresh lowercase ULID.
#[must_use]
pub fn new_ulid() -> String {
    let generator = IDS.get_or_init(|| Mutex::new(ulid::Generator::new()));
    let mut generator = generator
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let id: ulid::Ulid = generator
        .generate()
        .unwrap_or_else(|_| ulid::Ulid::from_datetime(SystemTime::now()));
    id.to_string().to_ascii_lowercase()
}

/// One canonical request built by the client.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnRequest {
    pub request_id: String,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub model: Option<String>,
    pub stream: bool,
    pub messages: Vec<PromptMessage>,
    pub metadata: Option<Value>,
    pub idempotency_key: Option<String>,
}

impl TurnRequest {
    /// Build a client-history request with fresh lowercase ULID IDs.
    #[must_use]
    pub fn new(messages: Vec<PromptMessage>) -> Self {
        Self {
            request_id: new_ulid(),
            session_id: None,
            turn_id: Some(new_ulid()),
            model: None,
            stream: false,
            messages,
            metadata: None,
            idempotency_key: None,
        }
    }

    /// Mark this logical request for an explicit retry.
    #[must_use]
    pub fn idempotent(mut self) -> Self {
        self.idempotency_key = Some(self.request_id.clone());
        self
    }

    /// Canonical JSON body. Omitted optional fields are not sent.
    #[must_use]
    pub fn body(&self) -> Value {
        let mut body = Map::new();
        body.insert("protocol_version".into(), json!("1"));
        body.insert("request_id".into(), json!(self.request_id));
        body.insert("stream".into(), json!(self.stream));
        body.insert("messages".into(), json!(self.messages));
        if let Some(session_id) = &self.session_id {
            body.insert("session_id".into(), json!(session_id));
        }
        if let Some(turn_id) = &self.turn_id {
            body.insert("turn_id".into(), json!(turn_id));
        }
        if let Some(model) = &self.model {
            body.insert("model".into(), json!(model));
        }
        if let Some(metadata) = &self.metadata {
            body.insert("metadata".into(), metadata.clone());
        }
        Value::Object(body)
    }
}

/// Transport and protocol errors returned to Talk clients.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientError {
    Api {
        status: u16,
        error: ApiError,
        request_id: Option<String>,
    },
    Incomplete {
        last_event_id: Option<u64>,
        text: String,
    },
    Validation(String),
    Network(String),
    Timeout,
}

impl ClientError {
    /// True when a retry may succeed without changing the request.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Api { error, .. } => error.retryable,
            Self::Network(_) | Self::Timeout => true,
            Self::Incomplete { .. } | Self::Validation(_) => false,
        }
    }

    #[must_use]
    pub fn retry_after_ms(&self) -> Option<u64> {
        match self {
            Self::Api { error, .. } => error.retry_after_ms,
            _ => None,
        }
    }

    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::Api { error, .. } => &error.code,
            Self::Incomplete { .. } => "incomplete_stream",
            Self::Validation(_) => "invalid_response",
            Self::Network(_) => "unavailable",
            Self::Timeout => "timeout",
        }
    }
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Api {
                status,
                error,
                request_id,
            } => {
                write!(
                    formatter,
                    "HTTP {status} {}: {}",
                    error.code, error.message
                )?;
                if let Some(request_id) = request_id {
                    write!(formatter, " (request {request_id})")?;
                }
                Ok(())
            }
            Self::Incomplete {
                last_event_id,
                text,
            } => write!(
                formatter,
                "stream ended before a terminal event (last event {last_event_id:?}, {} text bytes)",
                text.len()
            ),
            Self::Validation(message) => write!(formatter, "invalid response: {message}"),
            Self::Network(message) => write!(formatter, "network error: {message}"),
            Self::Timeout => write!(formatter, "request timed out"),
        }
    }
}

impl std::error::Error for ClientError {}

/// Retry rules from Talk protocol Section 8.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_millis(250),
            max_delay: Duration::from_secs(4),
        }
    }
}

impl RetryPolicy {
    /// Decide whether the next attempt can retry this error.
    ///
    /// `attempt` is zero-based. Never retry after text became visible, and
    /// never retry a cancelled turn.
    #[must_use]
    pub fn can_retry(
        &self,
        attempt: u32,
        error: &ClientError,
        had_text_delta: bool,
        cancelled: bool,
    ) -> bool {
        if cancelled || had_text_delta || attempt >= self.max_attempts {
            return false;
        }
        match error {
            ClientError::Api { status, error, .. } => {
                if matches!(status, 400 | 401 | 403 | 404 | 409 | 413) {
                    return false;
                }
                if error.code == CANCELLED {
                    return false;
                }
                if *status == 429 {
                    return error.retryable;
                }
                *status >= 500 && error.retryable
            }
            ClientError::Network(_) | ClientError::Timeout => true,
            ClientError::Incomplete { .. } | ClientError::Validation(_) => false,
        }
    }

    /// Bounded exponential backoff with clock jitter.
    #[must_use]
    pub fn retry_delay(&self, attempt: u32, error: &ClientError) -> Duration {
        let jitter = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| (duration.subsec_nanos() % 1000) as f64 / 1000.0)
            .unwrap_or(0.0);
        self.retry_delay_with_jitter(attempt, error, jitter)
    }

    /// Deterministic delay calculation for tests. `jitter` is clamped to 0..=1.
    #[must_use]
    pub fn retry_delay_with_jitter(
        &self,
        attempt: u32,
        error: &ClientError,
        jitter: f64,
    ) -> Duration {
        if let Some(ms) = error.retry_after_ms() {
            return Duration::from_millis(ms);
        }
        let shift = attempt.min(16);
        let raw = self.base_delay.as_millis().saturating_mul(1u128 << shift);
        let capped = raw.min(u128::from(self.max_delay.as_millis())) as u64;
        let extra = (capped as f64 * 0.25 * jitter.clamp(0.0, 1.0)) as u64;
        Duration::from_millis(capped.saturating_add(extra).min(self.max_delay.as_millis() as u64))
    }
}

/// Decode the common Talk error envelope or a legacy subset.
#[must_use]
pub fn decode_http_error(status: u16, body: &[u8], retry_after_header: Option<&str>) -> ClientError {
    let value: Option<Value> = serde_json::from_slice(body).ok();
    let envelope_request_id = value
        .as_ref()
        .and_then(|value| value.get("request_id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let header_retry = retry_after_header.and_then(parse_retry_after_ms);

    if let Some(error_value) = value
        .as_ref()
        .and_then(|value| value.get("error"))
        .filter(|value| value.is_object())
    {
        let code = error_value
            .get("code")
            .and_then(Value::as_str)
            .filter(|code| !code.is_empty())
            .unwrap_or("internal_error")
            .to_string();
        let message = error_value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("request failed")
            .to_string();
        let retryable = error_value
            .get("retryable")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| default_retryable(&code));
        let retry_after_ms = error_value
            .get("retry_after_ms")
            .and_then(Value::as_u64)
            .or(header_retry);
        let details = error_value.get("details").cloned();
        return ClientError::Api {
            status,
            error: ApiError {
                code,
                message,
                retryable,
                retry_after_ms,
                details,
            },
            request_id: envelope_request_id,
        };
    }

    let fallback_code = match status {
        400 => "invalid_request",
        401 => "unauthorized",
        403 => "forbidden",
        404 => "not_found",
        409 => "request_conflict",
        413 => "context_too_large",
        429 => "rate_limited",
        502 => "upstream_error",
        503 => "unavailable",
        504 => "upstream_timeout",
        _ => "internal_error",
    };
    let message = String::from_utf8_lossy(body).trim().to_string();
    let error = ApiError {
        code: fallback_code.to_string(),
        message: if message.is_empty() {
            format!("HTTP {status}")
        } else {
            message
        },
        retryable: default_retryable(fallback_code),
        retry_after_ms: header_retry,
        details: None,
    };
    ClientError::Api {
        status,
        error,
        request_id: envelope_request_id,
    }
}

fn parse_retry_after_ms(value: &str) -> Option<u64> {
    let trimmed = value.trim();
    if let Ok(seconds) = trimmed.parse::<u64>() {
        return Some(seconds.saturating_mul(1000));
    }
    None
}

/// Parse one `ApiError` from a failed event or inline error object.
pub fn parse_api_error(value: &Value) -> Result<ApiError, ClientError> {
    let object = value
        .as_object()
        .ok_or_else(|| ClientError::Validation("error must be an object".into()))?;
    let code = object
        .get("code")
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty())
        .ok_or_else(|| ClientError::Validation("error.code must be a string".into()))?;
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .ok_or_else(|| ClientError::Validation("error.message must be a string".into()))?;
    let retryable = object
        .get("retryable")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| default_retryable(code));
    let retry_after_ms = object.get("retry_after_ms").and_then(Value::as_u64);
    let details = object.get("details").cloned();
    Ok(ApiError {
        code: code.to_string(),
        message: message.to_string(),
        retryable,
        retry_after_ms,
        details,
    })
}

/// One validated canonical event as seen by a client.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientEvent {
    Started {
        request_id: String,
        session_id: String,
        turn_id: String,
        model: String,
        created_at: String,
    },
    TextDelta {
        seq: u64,
        delta: String,
    },
    ToolStarted {
        call_id: String,
        name: String,
        command: String,
    },
    ToolFinished {
        call_id: String,
        ok: bool,
        output: Option<String>,
        error: Option<String>,
    },
    Completed(TurnResult),
    Failed(ApiError),
    Cancelled {
        reason: String,
    },
}

impl ClientEvent {
    #[must_use]
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed(_) | Self::Failed(_) | Self::Cancelled { .. })
    }
}

#[derive(Debug, Deserialize)]
struct StartedData {
    request_id: String,
    session_id: String,
    turn_id: String,
    model: String,
    created_at: String,
}

#[derive(Debug, Deserialize)]
struct DeltaData {
    seq: u64,
    delta: String,
}

#[derive(Debug, Deserialize)]
struct ToolStartedData {
    call_id: String,
    name: String,
    command: String,
}

#[derive(Debug, Deserialize)]
struct ToolFinishedData {
    call_id: String,
    ok: bool,
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CompletedData {
    #[serde(flatten)]
    result: TurnResult,
}

#[derive(Debug, Deserialize)]
struct CancelledData {
    reason: String,
}

/// Stateful validator for one canonical turn event stream.
#[derive(Debug, Clone)]
pub struct EventValidator {
    expected_request_id: Option<String>,
    expected_session_id: Option<String>,
    expected_turn_id: Option<String>,
    next_event_id: u64,
    next_seq: u64,
    started: bool,
    terminal: bool,
    last_event_id: Option<u64>,
    delta_count: u64,
    text: String,
    open_tool: Option<String>,
    tool_calls: HashMap<String, String>,
}

impl EventValidator {
    #[must_use]
    pub fn new(request: &TurnRequest) -> Self {
        Self {
            expected_request_id: Some(request.request_id.clone()),
            expected_session_id: request.session_id.clone(),
            expected_turn_id: request.turn_id.clone(),
            next_event_id: 1,
            next_seq: 0,
            started: false,
            terminal: false,
            last_event_id: None,
            delta_count: 0,
            text: String::new(),
            open_tool: None,
            tool_calls: HashMap::new(),
        }
    }

    #[must_use]
    pub fn is_terminal(&self) -> bool {
        self.terminal
    }

    #[must_use]
    pub fn last_event_id(&self) -> Option<u64> {
        self.last_event_id
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Validate one parsed SSE frame and return its canonical event when known.
    pub fn process(&mut self, frame: SseFrame) -> Result<Option<ClientEvent>, ClientError> {
        if self.terminal {
            return Err(ClientError::Validation(
                "event received after a terminal event".into(),
            ));
        }
        let event_name = frame
            .event
            .as_deref()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| ClientError::Validation("SSE frame needs an event name".into()))?
            .to_string();
        let raw_id = frame
            .id
            .as_deref()
            .ok_or_else(|| ClientError::Validation("SSE frame needs an id".into()))?;
        let id = raw_id
            .parse::<u64>()
            .map_err(|_| ClientError::Validation(format!("invalid SSE event id `{raw_id}`")))?;
        if id != self.next_event_id {
            return Err(ClientError::Validation(format!(
                "expected SSE event id {}, got {id}",
                self.next_event_id
            )));
        }
        self.next_event_id += 1;
        self.last_event_id = Some(id);

        let data_text = frame
            .data
            .as_deref()
            .ok_or_else(|| ClientError::Validation("SSE frame needs data".into()))?;
        let data: Value = serde_json::from_str(data_text).map_err(|error| {
            ClientError::Validation(format!("malformed JSON in {event_name}: {error}"))
        })?;

        if !self.started {
            if event_name == TURN_STARTED {
                return self.started(data).map(Some);
            }
            return Err(ClientError::Validation(format!(
                "first event must be {TURN_STARTED}, got {event_name}"
            )));
        }

        match event_name.as_str() {
            TURN_STARTED => Err(ClientError::Validation(
                "turn.started must appear only once".into(),
            )),
            TEXT_DELTA => self.delta(data).map(Some),
            TOOL_STARTED => self.tool_started(data).map(Some),
            TOOL_FINISHED => self.tool_finished(data).map(Some),
            TURN_COMPLETED => self.completed(data).map(Some),
            TURN_FAILED => self.failed(data).map(Some),
            TURN_CANCELLED => self.cancelled(data).map(Some),
            _ => Ok(None),
        }
    }

    /// Close the stream. A stream without a terminal event is incomplete.
    pub fn finish(&self) -> Result<(), ClientError> {
        if self.terminal {
            Ok(())
        } else {
            Err(ClientError::Incomplete {
                last_event_id: self.last_event_id,
                text: self.text.clone(),
            })
        }
    }

    fn started(&mut self, data: Value) -> Result<ClientEvent, ClientError> {
        let parsed: StartedData = serde_json::from_value(data)
            .map_err(|error| ClientError::Validation(format!("bad turn.started: {error}")))?;
        if let Some(expected) = &self.expected_request_id {
            if &parsed.request_id != expected {
                return Err(ClientError::Validation(
                    "turn.started request_id does not match the request".into(),
                ));
            }
        }
        if let Some(expected) = &self.expected_session_id {
            if &parsed.session_id != expected {
                return Err(ClientError::Validation(
                    "turn.started session_id does not match the request".into(),
                ));
            }
        }
        if let Some(expected) = &self.expected_turn_id {
            if &parsed.turn_id != expected {
                return Err(ClientError::Validation(
                    "turn.started turn_id does not match the request".into(),
                ));
            }
        }
        self.started = true;
        Ok(ClientEvent::Started {
            request_id: parsed.request_id,
            session_id: parsed.session_id,
            turn_id: parsed.turn_id,
            model: parsed.model,
            created_at: parsed.created_at,
        })
    }

    fn delta(&mut self, data: Value) -> Result<ClientEvent, ClientError> {
        let parsed: DeltaData = serde_json::from_value(data)
            .map_err(|error| ClientError::Validation(format!("bad text.delta: {error}")))?;
        if parsed.seq != self.next_seq {
            return Err(ClientError::Validation(format!(
                "expected text.delta seq {}, got {}",
                self.next_seq, parsed.seq
            )));
        }
        self.next_seq += 1;
        self.delta_count += 1;
        self.text.push_str(&parsed.delta);
        Ok(ClientEvent::TextDelta {
            seq: parsed.seq,
            delta: parsed.delta,
        })
    }

    fn tool_started(&mut self, data: Value) -> Result<ClientEvent, ClientError> {
        let parsed: ToolStartedData = serde_json::from_value(data)
            .map_err(|error| ClientError::Validation(format!("bad tool.started: {error}")))?;
        if parsed.call_id.is_empty() {
            return Err(ClientError::Validation("tool.started call_id is empty".into()));
        }
        if self.open_tool.is_some() || self.tool_calls.contains_key(&parsed.call_id) {
            return Err(ClientError::Validation(
                "tools must run one at a time with unique call_id values".into(),
            ));
        }
        self.open_tool = Some(parsed.call_id.clone());
        self.tool_calls
            .insert(parsed.call_id.clone(), parsed.name.clone());
        Ok(ClientEvent::ToolStarted {
            call_id: parsed.call_id,
            name: parsed.name,
            command: parsed.command,
        })
    }

    fn tool_finished(&mut self, data: Value) -> Result<ClientEvent, ClientError> {
        let parsed: ToolFinishedData = serde_json::from_value(data)
            .map_err(|error| ClientError::Validation(format!("bad tool.finished: {error}")))?;
        if self.open_tool.as_deref() != Some(parsed.call_id.as_str()) {
            return Err(ClientError::Validation(
                "tool.finished must match the open tool.started call_id".into(),
            ));
        }
        if parsed.ok && parsed.output.is_none() {
            return Err(ClientError::Validation(
                "tool.finished with ok true needs output".into(),
            ));
        }
        if !parsed.ok && parsed.error.is_none() {
            return Err(ClientError::Validation(
                "tool.finished with ok false needs error".into(),
            ));
        }
        self.open_tool = None;
        Ok(ClientEvent::ToolFinished {
            call_id: parsed.call_id,
            ok: parsed.ok,
            output: parsed.output,
            error: parsed.error,
        })
    }

    fn completed(&mut self, data: Value) -> Result<ClientEvent, ClientError> {
        if let Some(open) = &self.open_tool {
            return Err(ClientError::Validation(format!(
                "tool call {open} did not finish before turn.completed"
            )));
        }
        let parsed: CompletedData = serde_json::from_value(data)
            .map_err(|error| ClientError::Validation(format!("bad turn.completed: {error}")))?;
        let mut result = parsed.result;
        if let Some(expected) = &self.expected_request_id {
            if &result.request_id != expected {
                return Err(ClientError::Validation(
                    "turn.completed request_id does not match the request".into(),
                ));
            }
        }
        if let Some(expected) = &self.expected_session_id {
            if &result.session_id != expected {
                return Err(ClientError::Validation(
                    "turn.completed session_id does not match the request".into(),
                ));
            }
        }
        if let Some(expected) = &self.expected_turn_id {
            if &result.turn_id != expected {
                return Err(ClientError::Validation(
                    "turn.completed turn_id does not match the request".into(),
                ));
            }
        }
        validate_finish_reason(&result.finish_reason)?;
        let Some(delta_count) = result.delta_count else {
            return Err(ClientError::Validation(
                "turn.completed needs delta_count in a stream".into(),
            ));
        };
        if delta_count != self.delta_count {
            return Err(ClientError::Validation(format!(
                "turn.completed delta_count {delta_count} does not match {} deltas",
                self.delta_count
            )));
        }
        if result.text != self.text {
            return Err(ClientError::Validation(
                "turn.completed text does not match concatenated deltas".into(),
            ));
        }
        validate_usage(result.usage)?;
        self.terminal = true;
        result.delta_count = Some(delta_count);
        Ok(ClientEvent::Completed(result))
    }

    fn failed(&mut self, data: Value) -> Result<ClientEvent, ClientError> {
        let error = parse_api_error(&data)?;
        self.terminal = true;
        Ok(ClientEvent::Failed(error))
    }

    fn cancelled(&mut self, data: Value) -> Result<ClientEvent, ClientError> {
        let parsed: CancelledData = serde_json::from_value(data)
            .map_err(|error| ClientError::Validation(format!("bad turn.cancelled: {error}")))?;
        if parsed.reason.trim().is_empty() {
            return Err(ClientError::Validation(
                "turn.cancelled reason is empty".into(),
            ));
        }
        self.terminal = true;
        Ok(ClientEvent::Cancelled {
            reason: parsed.reason,
        })
    }
}

fn validate_finish_reason(value: &str) -> Result<(), ClientError> {
    if matches!(value, "stop" | "length" | "content_filter") {
        Ok(())
    } else {
        Err(ClientError::Validation(format!(
            "unsupported finish_reason `{value}`"
        )))
    }
}

fn validate_usage(usage: Option<Usage>) -> Result<(), ClientError> {
    if let Some(usage) = usage {
        if usage.total_tokens != usage.input_tokens.saturating_add(usage.output_tokens) {
            return Err(ClientError::Validation(
                "usage total_tokens does not equal input_tokens + output_tokens".into(),
            ));
        }
    }
    Ok(())
}

/// Canonical client for one Talk server origin.
#[derive(Clone)]
pub struct CanonicalClient {
    base_url: String,
    http: reqwest::Client,
}

impl CanonicalClient {
    /// Create a client for a server origin such as `http://127.0.0.1:8901`.
    pub fn new(base_url: &str) -> Result<Self, ClientError> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(map_reqwest)?;
        Ok(Self {
            base_url: base_url.trim().trim_end_matches('/').to_string(),
            http,
        })
    }

    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Build a new client-history turn request with fresh IDs.
    #[must_use]
    pub fn new_turn(&self, messages: Vec<PromptMessage>) -> TurnRequest {
        TurnRequest::new(messages)
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    fn request_builder(&self, request: &TurnRequest, accept: &str) -> reqwest::RequestBuilder {
        let mut builder = self
            .http
            .post(self.endpoint("/v1/chat/completions"))
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, accept)
            .header("x-talk-protocol", "1")
            .header("x-request-id", &request.request_id)
            .json(&request.body());
        if let Some(key) = &request.idempotency_key {
            builder = builder.header("idempotency-key", key);
        }
        builder
    }

    /// Send a canonical streaming request and return a validated event stream.
    pub async fn turn_stream(&self, request: &TurnRequest) -> Result<TurnStream, ClientError> {
        let response = tokio::time::timeout(
            COMPLETE_TIMEOUT,
            self.request_builder(request, "text/event-stream").send(),
        )
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(map_reqwest)?;
        let status = response.status();
        if !status.is_success() {
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let body = tokio::time::timeout(
                Duration::from_secs(10),
                response.bytes(),
            )
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(map_reqwest)?;
            return Err(decode_http_error(
                status.as_u16(),
                &body,
                retry_after.as_deref(),
            ));
        }
        let bytes = response.bytes_stream();
        Ok(TurnStream {
            bytes: Box::pin(bytes),
            parser: SseParser::new(),
            frames: VecDeque::new(),
            validator: EventValidator::new(request),
            eof: false,
        })
    }

    /// Send a canonical complete (non-stream) request.
    pub async fn turn_complete(&self, request: &TurnRequest) -> Result<TurnResult, ClientError> {
        let response = tokio::time::timeout(
            COMPLETE_TIMEOUT,
            self.request_builder(request, "application/json").send(),
        )
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(map_reqwest)?;
        let status = response.status();
        if !status.is_success() {
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let body = tokio::time::timeout(
                Duration::from_secs(10),
                response.bytes(),
            )
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(map_reqwest)?;
            return Err(decode_http_error(
                status.as_u16(),
                &body,
                retry_after.as_deref(),
            ));
        }
        let bytes = tokio::time::timeout(COMPLETE_TIMEOUT, response.bytes())
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(map_reqwest)?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err(ClientError::Validation(
                "complete response body is too large".into(),
            ));
        }
        let result: TurnResult = serde_json::from_slice(&bytes)
            .map_err(|error| ClientError::Validation(format!("bad complete response: {error}")))?;
        validate_complete_result(request, result)
    }

    /// Cancel one turn by request ID on the server.
    pub async fn cancel_request(
        &self,
        request_id: &str,
        session_id: Option<&str>,
        turn_id: Option<&str>,
        reason: &str,
    ) -> Result<Value, ClientError> {
        let mut body = Map::new();
        if let Some(session_id) = session_id {
            body.insert("session_id".into(), json!(session_id));
        }
        if let Some(turn_id) = turn_id {
            body.insert("turn_id".into(), json!(turn_id));
        }
        body.insert("reason".into(), json!(reason));

        let response = tokio::time::timeout(
            CANCEL_TIMEOUT,
            self.http
                .post(self.endpoint(&format!("/v1/requests/{request_id}/cancel")))
                .header(CONTENT_TYPE, "application/json")
                .json(&Value::Object(body))
                .send(),
        )
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(map_reqwest)?;
        let status = response.status();
        let bytes = tokio::time::timeout(CANCEL_TIMEOUT, response.bytes())
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(map_reqwest)?;
        if !status.is_success() {
            return Err(decode_http_error(status.as_u16(), &bytes, None));
        }
        serde_json::from_slice(&bytes)
            .map_err(|error| ClientError::Validation(format!("bad cancel response: {error}")))
    }
}

fn validate_complete_result(
    request: &TurnRequest,
    result: TurnResult,
) -> Result<TurnResult, ClientError> {
    if result.request_id != request.request_id {
        return Err(ClientError::Validation(
            "complete response request_id does not match the request".into(),
        ));
    }
    if let Some(expected) = &request.session_id {
        if &result.session_id != expected {
            return Err(ClientError::Validation(
                "complete response session_id does not match the request".into(),
            ));
        }
    }
    if let Some(expected) = &request.turn_id {
        if &result.turn_id != expected {
            return Err(ClientError::Validation(
                "complete response turn_id does not match the request".into(),
            ));
        }
    }
    if result.turn_id.is_empty() || result.session_id.is_empty() || result.model.is_empty() {
        return Err(ClientError::Validation(
            "complete response is missing correlation fields".into(),
        ));
    }
    if result.delta_count.is_some() {
        return Err(ClientError::Validation(
            "complete response must omit delta_count".into(),
        ));
    }
    validate_finish_reason(&result.finish_reason)?;
    validate_usage(result.usage)?;
    Ok(result)
}

fn map_reqwest(error: reqwest::Error) -> ClientError {
    if error.is_timeout() {
        ClientError::Timeout
    } else {
        ClientError::Network(error.to_string())
    }
}

type ByteStream = Pin<Box<dyn Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send>>;

/// Streaming response with incremental SSE validation.
pub struct TurnStream {
    bytes: ByteStream,
    parser: SseParser,
    frames: VecDeque<SseFrame>,
    validator: EventValidator,
    eof: bool,
}

impl TurnStream {
    /// Read the next canonical event. Returns `None` after a terminal event.
    pub async fn next_event(&mut self) -> Result<Option<ClientEvent>, ClientError> {
        loop {
            if self.validator.is_terminal() {
                if let Some(frame) = self.frames.pop_front() {
                    self.validator.process(frame)?;
                }
                return Ok(None);
            }
            if let Some(frame) = self.frames.pop_front() {
                if let Some(event) = self.validator.process(frame)? {
                    return Ok(Some(event));
                }
                continue;
            }
            if self.eof {
                if let Some(frame) = self.parser.finish() {
                    if let Some(event) = self.validator.process(frame)? {
                        return Ok(Some(event));
                    }
                }
                self.validator.finish()?;
                return Ok(None);
            }
            let chunk = tokio::time::timeout(STREAM_IDLE_TIMEOUT, self.bytes.next())
                .await
                .map_err(|_| ClientError::Timeout)?;
            match chunk {
                Some(Ok(bytes)) => self.frames.extend(self.parser.push(&bytes)),
                Some(Err(error)) => return Err(map_reqwest(error)),
                None => self.eof = true,
            }
        }
    }
}

/// Build a canonical error envelope for an API status and error object.
#[must_use]
pub fn error_json(error: &ApiError, request_id: Option<&str>) -> Value {
    serde_json::to_value(ErrorEnvelope::new(
        error.clone(),
        request_id.map(str::to_string),
    ))
    .unwrap_or_else(|_| json!({"error": {"code": error.code, "message": error.message}}))
}

/// Parse ISO-8601 timestamp into Unix seconds for OpenAI `created`.
#[must_use]
pub fn unix_seconds(created_at: &str) -> u64 {
    chrono::DateTime::parse_from_rfc3339(created_at)
        .ok()
        .and_then(|date| u64::try_from(date.timestamp()).ok())
        .or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_secs())
        })
        .unwrap_or(0)
}

/// Check a response status code considered successful.
#[must_use]
pub fn is_success(status: StatusCode) -> bool {
    status.is_success()
}

#[cfg(test)]
mod tests {
    use super::*;
    use talk_protocol::sse::encode_event;

    fn request() -> TurnRequest {
        let mut request = TurnRequest::new(vec![PromptMessage {
            role: "user".into(),
            content: "Hello.".into(),
        }]);
        request.request_id = "01jexample000000000000000020".into();
        request.turn_id = Some("01jexample000000000000000030".into());
        request
    }

    fn started_frame(id: u64) -> SseFrame {
        SseFrame {
            id: Some(id.to_string()),
            event: Some(TURN_STARTED.into()),
            data: Some(
                json!({
                    "request_id": "01jexample000000000000000020",
                    "session_id": "01jexample000000000000000010",
                    "turn_id": "01jexample000000000000000030",
                    "model": "talk",
                    "created_at": "2026-12-20T16:00:00Z"
                })
                .to_string(),
            ),
        }
    }

    fn delta_frame(id: u64, seq: u64, delta: &str) -> SseFrame {
        SseFrame {
            id: Some(id.to_string()),
            event: Some(TEXT_DELTA.into()),
            data: Some(json!({"seq": seq, "delta": delta}).to_string()),
        }
    }

    fn completed_frame(id: u64, text: &str, delta_count: u64) -> SseFrame {
        SseFrame {
            id: Some(id.to_string()),
            event: Some(TURN_COMPLETED.into()),
            data: Some(
                json!({
                    "request_id": "01jexample000000000000000020",
                    "session_id": "01jexample000000000000000010",
                    "turn_id": "01jexample000000000000000030",
                    "model": "talk",
                    "created_at": "2026-12-20T16:00:00Z",
                    "text": text,
                    "finish_reason": "stop",
                    "steps": 1,
                    "usage": {"input_tokens": 3, "output_tokens": 2, "total_tokens": 5},
                    "delta_count": delta_count
                })
                .to_string(),
            ),
        }
    }

    fn valid_stream_bytes() -> Vec<u8> {
        let mut text = String::new();
        text.push_str(": keepalive\n\n");
        text.push_str(&encode_event(1, TURN_STARTED, &serde_json::to_value(json!({
            "request_id": "01jexample000000000000000020",
            "session_id": "01jexample000000000000000010",
            "turn_id": "01jexample000000000000000030",
            "model": "talk",
            "created_at": "2026-12-20T16:00:00Z"
        })).unwrap()));
        text.push_str(&encode_event(2, TEXT_DELTA, &json!({"seq": 0, "delta": "Hi"})));
        text.push_str(&encode_event(3, TURN_COMPLETED, &serde_json::to_value(json!({
            "request_id": "01jexample000000000000000020",
            "session_id": "01jexample000000000000000010",
            "turn_id": "01jexample000000000000000030",
            "model": "talk",
            "created_at": "2026-12-20T16:00:00Z",
            "text": "Hi",
            "finish_reason": "stop",
            "steps": 1,
            "usage": {"input_tokens": 3, "output_tokens": 2, "total_tokens": 5},
            "delta_count": 1
        })).unwrap()));
        text.into_bytes()
    }

    #[test]
    fn parses_split_frames_comments_and_multiple_fields() {
        let request = request();
        let mut validator = EventValidator::new(&request);
        let mut parser = SseParser::new();
        let bytes = valid_stream_bytes();
        let mut events = Vec::new();
        for byte in bytes {
            for frame in parser.push(&[byte]) {
                if let Some(event) = validator.process(frame).unwrap() {
                    events.push(event);
                }
            }
        }
        if let Some(frame) = parser.finish() {
            if let Some(event) = validator.process(frame).unwrap() {
                events.push(event);
            }
        }
        validator.finish().unwrap();
        assert_eq!(events.len(), 3);
        assert!(matches!(events[0], ClientEvent::Started { .. }));
        assert_eq!(
            events[1],
            ClientEvent::TextDelta {
                seq: 0,
                delta: "Hi".into()
            }
        );
        assert!(events[2].is_terminal());

        let reordered = SseFrame {
            id: Some("1".into()),
            event: Some(TURN_STARTED.into()),
            data: started_frame(1).data,
        };
        assert!(EventValidator::new(&request)
            .process(reordered)
            .unwrap()
            .is_some());
    }

    #[test]
    fn rejects_malformed_json_ids_and_sequence_gaps() {
        let request = request();
        let mut validator = EventValidator::new(&request);
        validator.process(started_frame(1)).unwrap();

        let mut bad_json = EventValidator::new(&request);
        bad_json.process(started_frame(1)).unwrap();
        let frame = SseFrame {
            id: Some("2".into()),
            event: Some(TEXT_DELTA.into()),
            data: Some("{not json".into()),
        };
        assert!(matches!(
            bad_json.process(frame),
            Err(ClientError::Validation(_))
        ));

        let mut gap = EventValidator::new(&request);
        gap.process(started_frame(1)).unwrap();
        assert!(matches!(
            gap.process(delta_frame(2, 1, "x")),
            Err(ClientError::Validation(_))
        ));

        let mut id_gap = EventValidator::new(&request);
        id_gap.process(started_frame(1)).unwrap();
        assert!(matches!(
            id_gap.process(delta_frame(3, 0, "x")),
            Err(ClientError::Validation(_))
        ));
    }

    #[test]
    fn rejects_events_after_terminal_and_incomplete_streams() {
        let request = request();
        let mut validator = EventValidator::new(&request);
        assert!(matches!(
            validator.finish(),
            Err(ClientError::Incomplete { .. })
        ));
        validator.process(started_frame(1)).unwrap();
        validator.process(delta_frame(2, 0, "Hi")).unwrap();
        validator
            .process(completed_frame(3, "Hi", 1))
            .unwrap();
        assert!(validator.is_terminal());
        assert!(matches!(
            validator.process(delta_frame(4, 1, "late")),
            Err(ClientError::Validation(_))
        ));
    }

    #[test]
    fn rejects_delta_count_text_and_tool_pairing_mismatches() {
        let request = request();

        let mut count = EventValidator::new(&request);
        count.process(started_frame(1)).unwrap();
        count.process(delta_frame(2, 0, "Hi")).unwrap();
        assert!(matches!(
            count.process(completed_frame(3, "Hi", 2)),
            Err(ClientError::Validation(_))
        ));

        let mut text = EventValidator::new(&request);
        text.process(started_frame(1)).unwrap();
        text.process(delta_frame(2, 0, "Hi")).unwrap();
        assert!(matches!(
            text.process(completed_frame(3, "Other", 1)),
            Err(ClientError::Validation(_))
        ));

        let mut unpaired = EventValidator::new(&request);
        unpaired.process(started_frame(1)).unwrap();
        let started = SseFrame {
            id: Some("2".into()),
            event: Some(TOOL_STARTED.into()),
            data: Some(
                json!({"call_id": "call_01", "name": "bash", "command": "ls"})
                    .to_string(),
            ),
        };
        unpaired.process(started).unwrap();
        assert!(matches!(
            unpaired.process(completed_frame(3, "", 0)),
            Err(ClientError::Validation(_))
        ));
    }

    #[test]
    fn decodes_unknown_error_codes_and_retry_after_header() {
        let body = br#"{"error":{"code":"new_code","message":"try later","retryable":true,"details":{"x":1}},"request_id":"r"}"#;
        let error = decode_http_error(503, body, Some("2"));
        match error {
            ClientError::Api {
                status,
                error,
                request_id,
            } => {
                assert_eq!(status, 503);
                assert_eq!(error.code, "new_code");
                assert!(error.retryable);
                assert_eq!(error.retry_after_ms, Some(2000));
                assert_eq!(request_id.as_deref(), Some("r"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn retry_rules_follow_protocol_section_8() {
        let policy = RetryPolicy::default();
        let api = |status: u16, code: &str, retryable: bool| ClientError::Api {
            status,
            error: ApiError {
                code: code.into(),
                message: "x".into(),
                retryable,
                retry_after_ms: None,
                details: None,
            },
            request_id: None,
        };
        assert!(!policy.can_retry(0, &api(400, "invalid_request", false), false, false));
        assert!(!policy.can_retry(0, &api(409, "request_conflict", false), false, false));
        assert!(!policy.can_retry(0, &api(413, "context_too_large", false), false, false));
        assert!(!policy.can_retry(0, &api(403, "forbidden", false), false, false));
        assert!(!policy.can_retry(0, &api(404, "not_found", false), false, false));
        assert!(!policy.can_retry(0, &api(401, "unauthorized", false), false, false));
        assert!(!policy.can_retry(0, &api(503, "cancelled", false), false, true));
        assert!(!policy.can_retry(0, &api(503, "cancelled", false), false, false));
        assert!(!policy.can_retry(0, &api(503, "unavailable", true), true, false));
        assert!(!policy.can_retry(0, &api(500, "internal_error", false), false, false));
        assert!(policy.can_retry(0, &api(429, "rate_limited", true), false, false));
        assert!(policy.can_retry(0, &api(503, "unavailable", true), false, false));
        assert!(policy.can_retry(0, &ClientError::Network("reset".into()), false, false));
        assert!(policy.can_retry(0, &ClientError::Timeout, false, false));
        assert!(!policy.can_retry(3, &api(503, "unavailable", true), false, false));
        assert!(!policy.can_retry(
            0,
            &ClientError::Incomplete {
                last_event_id: Some(1),
                text: "x".into()
            },
            false,
            false
        ));
        assert!(!policy.can_retry(
            0,
            &ClientError::Validation("bad".into()),
            false,
            false
        ));
    }

    #[test]
    fn retry_delay_honors_retry_after_and_bounds_backoff() {
        let policy = RetryPolicy::default();
        let with_retry_after = ClientError::Api {
            status: 429,
            error: ApiError {
                code: "rate_limited".into(),
                message: "slow".into(),
                retryable: true,
                retry_after_ms: Some(1500),
                details: None,
            },
            request_id: None,
        };
        assert_eq!(
            policy.retry_delay_with_jitter(1, &with_retry_after, 0.5),
            Duration::from_millis(1500)
        );
        let network = ClientError::Network("reset".into());
        assert_eq!(
            policy.retry_delay_with_jitter(0, &network, 0.0),
            Duration::from_millis(250)
        );
        assert_eq!(
            policy.retry_delay_with_jitter(0, &network, 1.0),
            Duration::from_millis(312)
        );
        assert_eq!(
            policy.retry_delay_with_jitter(10, &network, 1.0),
            Duration::from_millis(4000)
        );
    }

    #[test]
    fn request_body_uses_canonical_fields_and_lowercase_ulids() {
        let request = TurnRequest::new(vec![PromptMessage {
            role: "user".into(),
            content: "Hi".into(),
        }]);
        assert!(talk_protocol::is_lowercase_ulid(&request.request_id));
        assert!(talk_protocol::is_lowercase_ulid(
            request.turn_id.as_deref().unwrap()
        ));
        let body = request.body();
        assert_eq!(body["protocol_version"], "1");
        assert_eq!(body["request_id"], request.request_id);
        assert_eq!(body["messages"][0]["role"], "user");
        assert!(body.get("message").is_none());
        assert_eq!(
            request.clone().idempotent().idempotency_key.as_deref(),
            Some(request.request_id.as_str())
        );
    }
}
