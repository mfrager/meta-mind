//! SSE parsing and terminal-event assertions.

use serde_json::Value;

pub const CANONICAL_TERMINALS: &[&str] = &["turn.completed", "turn.failed", "turn.cancelled"];
pub const VCHP_TERMINALS: &[&str] = &["response.completed", "response.failed"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub id: Option<u64>,
    pub event: Option<String>,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NamedEvent {
    pub id: Option<u64>,
    pub name: String,
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventError {
    EarlyClose(String),
    ExtraTerminal(String),
    Parse(String),
}

impl std::fmt::Display for EventError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EventError::EarlyClose(detail) => write!(formatter, "stream closed early: {detail}"),
            EventError::ExtraTerminal(detail) => {
                write!(formatter, "extra terminal event: {detail}")
            }
            EventError::Parse(detail) => write!(formatter, "event parse error: {detail}"),
        }
    }
}

impl std::error::Error for EventError {}

/// Parse raw SSE bytes into frames in stream order.
#[must_use]
pub fn parse_sse(raw: &str) -> Vec<SseEvent> {
    let mut events = Vec::new();
    for frame in raw.split("\r\n\r\n").flat_map(|part| part.split("\n\n")) {
        let mut id = None;
        let mut event = None;
        let mut data_lines = Vec::new();
        for line in frame.lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("id:") {
                id = rest.trim().parse::<u64>().ok();
            } else if let Some(rest) = line.strip_prefix("event:") {
                event = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
            }
        }
        if event.is_some() || !data_lines.is_empty() || id.is_some() {
            events.push(SseEvent {
                id,
                event,
                data: data_lines.join("\n"),
            });
        }
    }
    events
}

/// Parse named SSE events with JSON data.
pub fn named_events(raw: &str) -> Result<Vec<NamedEvent>, EventError> {
    let mut out = Vec::new();
    for event in parse_sse(raw) {
        let Some(name) = event.event else {
            continue;
        };
        let data = if event.data.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&event.data)
                .map_err(|error| EventError::Parse(format!("{name}: {error}")))?
        };
        out.push(NamedEvent {
            id: event.id,
            name,
            data,
        });
    }
    Ok(out)
}

/// Assert that a stream has exactly one terminal event in `terminals`.
pub fn assert_single_terminal(
    events: &[NamedEvent],
    terminals: &[&str],
) -> Result<usize, EventError> {
    let matches: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| terminals.contains(&event.name.as_str()))
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [] => Err(EventError::EarlyClose(format!(
            "no terminal event in {:?}",
            events.iter().map(|e| e.name.as_str()).collect::<Vec<_>>()
        ))),
        [index] => {
            if *index + 1 == events.len() {
                Ok(*index)
            } else {
                Err(EventError::ExtraTerminal(format!(
                    "terminal {} is not the last event",
                    events[*index].name
                )))
            }
        }
        _ => Err(EventError::ExtraTerminal(format!(
            "found {} terminal events",
            matches.len()
        ))),
    }
}

/// Parse canonical SSE and require exactly one terminal event at the end.
pub fn canonical_events(raw: &str) -> Result<Vec<NamedEvent>, EventError> {
    let events = named_events(raw)?;
    assert_single_terminal(&events, CANONICAL_TERMINALS)?;
    Ok(events)
}

/// Parse VCHP SSE and require exactly one terminal event at the end.
pub fn vchp_events(raw: &str) -> Result<Vec<NamedEvent>, EventError> {
    let events = named_events(raw)?;
    assert_single_terminal(&events, VCHP_TERMINALS)?;
    Ok(events)
}

/// OpenAI SSE data payloads, without empty frames.
#[must_use]
pub fn openai_payloads(raw: &str) -> Vec<String> {
    parse_sse(raw)
        .into_iter()
        .filter(|event| event.event.is_none())
        .map(|event| event.data)
        .filter(|data| !data.is_empty())
        .collect()
}

/// Parse OpenAI chunks and require exactly one `[DONE]` marker at the end.
pub fn openai_chunks(raw: &str) -> Result<Vec<Value>, EventError> {
    let payloads = openai_payloads(raw);
    let done_positions: Vec<usize> = payloads
        .iter()
        .enumerate()
        .filter(|(_, payload)| payload.trim() == "[DONE]")
        .map(|(index, _)| index)
        .collect();
    match done_positions.as_slice() {
        [] => return Err(EventError::EarlyClose("missing [DONE]".into())),
        [index] if *index + 1 != payloads.len() => {
            return Err(EventError::ExtraTerminal(
                "payload after [DONE]".into(),
            ));
        }
        [_] => {}
        _ => return Err(EventError::ExtraTerminal("multiple [DONE] markers".into())),
    }
    let mut chunks = Vec::new();
    for payload in &payloads[..payloads.len() - 1] {
        let value: Value = serde_json::from_str(payload)
            .map_err(|error| EventError::Parse(format!("{error}: {payload}")))?;
        chunks.push(value);
    }
    Ok(chunks)
}
