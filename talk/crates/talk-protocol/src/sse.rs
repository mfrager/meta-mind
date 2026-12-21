//! Server-Sent Events framing helpers.

use serde_json::Value;

/// One parsed SSE frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseFrame {
    pub id: Option<String>,
    pub event: Option<String>,
    pub data: Option<String>,
}

/// Encode one application event as SSE text.
#[must_use]
pub fn encode_event(id: u64, event: &str, data: &Value) -> String {
    format!("id: {id}\nevent: {event}\ndata: {}\n\n", data)
}

/// Incremental SSE parser that tolerates arbitrary byte splits.
#[derive(Debug, Default)]
pub struct SseParser {
    buffer: String,
}

impl SseParser {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Push bytes and return every complete frame now available.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<SseFrame> {
        self.buffer.push_str(&String::from_utf8_lossy(bytes));
        let mut frames = Vec::new();
        loop {
            let Some(split) = frame_boundary(&self.buffer) else {
                break;
            };
            let frame = self.buffer[..split.0].to_string();
            self.buffer.drain(..split.1);
            if let Some(frame) = parse_frame(&frame) {
                frames.push(frame);
            }
        }
        frames
    }

    /// Flush a final frame that was not followed by a blank line.
    pub fn finish(&mut self) -> Option<SseFrame> {
        if self.buffer.trim().is_empty() {
            self.buffer.clear();
            return None;
        }
        let frame = std::mem::take(&mut self.buffer);
        parse_frame(&frame)
    }
}

fn frame_boundary(buffer: &str) -> Option<(usize, usize)> {
    let lf = buffer.find("\n\n").map(|index| (index, index + 2));
    let crlf = buffer.find("\r\n\r\n").map(|index| (index, index + 4));
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn parse_frame(frame: &str) -> Option<SseFrame> {
    let mut id = None;
    let mut event = None;
    let mut data = Vec::new();
    for line in frame.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("id:") {
            id = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("event:") {
            event = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
    }
    if id.is_none() && event.is_none() && data.is_empty() {
        return None;
    }
    Some(SseFrame {
        id,
        event,
        data: (!data.is_empty()).then(|| data.join("\n")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_events_split_at_every_byte() {
        let text = format!(
            ": keepalive\n\n{}",
            encode_event(1, "turn.started", &json!({"turn_id": "t"}))
        );
        let bytes = text.as_bytes();
        let mut parser = SseParser::new();
        let mut frames = Vec::new();
        for byte in bytes {
            frames.extend(parser.push(&[*byte]));
        }
        frames.extend(parser.finish());
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].id.as_deref(), Some("1"));
        assert_eq!(frames[0].event.as_deref(), Some("turn.started"));
        assert_eq!(
            serde_json::from_str::<Value>(frames[0].data.as_deref().unwrap()).unwrap()["turn_id"],
            "t"
        );
    }

    #[test]
    fn joins_multiline_data_and_ignores_comments() {
        let mut parser = SseParser::new();
        let frames = parser.push(b": comment\nevent: x\ndata: a\ndata: b\n\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].data.as_deref(), Some("a\nb"));
    }
}
