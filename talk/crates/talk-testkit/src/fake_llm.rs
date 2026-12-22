//! Scripted OpenAI-compatible model server for tests.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// One tool call in a scripted model reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptedToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

impl ScriptedToolCall {
    #[must_use]
    pub fn new(name: impl Into<String>, arguments: impl Into<String>) -> Self {
        Self {
            id: format!("call_{}", next_serial()),
            name: name.into(),
            arguments: arguments.into(),
        }
    }

    #[must_use]
    pub fn with_id(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments: arguments.into(),
        }
    }
}

/// One scripted model response.
#[derive(Debug, Clone)]
pub enum Reply {
    Text {
        chunks: Vec<String>,
        chunk_delay_ms: u64,
    },
    ToolCalls {
        text: Option<String>,
        calls: Vec<ScriptedToolCall>,
        chunk_delay_ms: u64,
    },
    Error {
        status: u16,
        message: String,
    },
    EarlyClose {
        chunks: Vec<String>,
        chunk_delay_ms: u64,
    },
    NoReply,
    Delayed {
        delay_ms: u64,
        inner: Box<Reply>,
    },
}

impl Reply {
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Reply::Text {
            chunks: vec![text.into()],
            chunk_delay_ms: 0,
        }
    }

    #[must_use]
    pub fn chunks(chunks: Vec<String>) -> Self {
        Reply::Text {
            chunks,
            chunk_delay_ms: 0,
        }
    }

    #[must_use]
    pub fn chunks_delayed(chunks: Vec<String>, chunk_delay_ms: u64) -> Self {
        Reply::Text {
            chunks,
            chunk_delay_ms,
        }
    }

    #[must_use]
    pub fn tool_calls(calls: Vec<ScriptedToolCall>) -> Self {
        Reply::ToolCalls {
            text: None,
            calls,
            chunk_delay_ms: 0,
        }
    }

    #[must_use]
    pub fn text_and_tool_calls(text: impl Into<String>, calls: Vec<ScriptedToolCall>) -> Self {
        Reply::ToolCalls {
            text: Some(text.into()),
            calls,
            chunk_delay_ms: 0,
        }
    }

    /// A hidden `frame` control call.
    #[must_use]
    pub fn frame_control(arguments: Value) -> Self {
        Reply::tool_calls(vec![ScriptedToolCall::new("frame", arguments.to_string())])
    }

    #[must_use]
    pub fn error(status: u16, message: impl Into<String>) -> Self {
        Reply::Error {
            status,
            message: message.into(),
        }
    }

    #[must_use]
    pub fn early_close(chunks: Vec<String>) -> Self {
        Reply::EarlyClose {
            chunks,
            chunk_delay_ms: 0,
        }
    }

    #[must_use]
    pub fn no_reply() -> Self {
        Reply::NoReply
    }

    #[must_use]
    pub fn delayed(delay_ms: u64, inner: Reply) -> Self {
        Reply::Delayed {
            delay_ms,
            inner: Box::new(inner),
        }
    }
}

/// One recorded model request. Tests assert on this record for prompt checks.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedRequest {
    pub path: String,
    pub body: Value,
    pub messages: Vec<Value>,
    pub tools: Vec<String>,
    pub model: Option<String>,
    pub max_tokens: Option<u64>,
    pub temperature: Option<f64>,
    pub cache_mode: Option<String>,
    pub stream: Option<bool>,
}

impl RecordedRequest {
    #[must_use]
    pub fn system_prompt(&self) -> String {
        self.messages
            .iter()
            .filter(|message| message["role"] == "system")
            .filter_map(|message| message["content"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[must_use]
    pub fn user_messages(&self) -> Vec<String> {
        self.messages
            .iter()
            .filter(|message| message["role"] == "user")
            .filter_map(|message| message["content"].as_str().map(str::to_string))
            .collect()
    }
}

struct Inner {
    script: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<RecordedRequest>>,
    stop: AtomicBool,
}

/// A loopback model server that serves a scripted sequence of replies.
pub struct FakeLlm {
    addr: SocketAddr,
    url: String,
    inner: Arc<Inner>,
    accept_thread: Option<JoinHandle<()>>,
}

impl FakeLlm {
    /// Start the server on a free loopback port.
    #[must_use]
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake model");
        listener
            .set_nonblocking(true)
            .expect("set fake model nonblocking");
        let addr = listener.local_addr().expect("fake model local addr");
        let inner = Arc::new(Inner {
            script: Mutex::new(VecDeque::new()),
            requests: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
        });
        let state = Arc::clone(&inner);
        let accept_thread = thread::spawn(move || {
            while !state.stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let state = Arc::clone(&state);
                        thread::spawn(move || handle_connection(stream, state));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            url: format!("http://{addr}"),
            inner,
            accept_thread: Some(accept_thread),
        }
    }

    /// Start with an initial script.
    #[must_use]
    pub fn with_script(replies: Vec<Reply>) -> Self {
        let server = Self::start();
        server.script(replies);
        server
    }

    /// Base URL, without `/v1`.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Replace the script with a new ordered list.
    pub fn script(&self, replies: Vec<Reply>) {
        let mut script = self.inner.script.lock().unwrap_or_else(|p| p.into_inner());
        script.clear();
        script.extend(replies);
    }

    /// Append replies to the end of the script.
    pub fn push(&self, reply: Reply) {
        self.inner
            .script
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push_back(reply);
    }

    /// All recorded requests in arrival order.
    #[must_use]
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.inner
            .requests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    #[must_use]
    pub fn last_request(&self) -> Option<RecordedRequest> {
        self.inner
            .requests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .last()
            .cloned()
    }

    /// Wait until at least `count` requests are recorded or the timeout ends.
    pub fn wait_for_requests(&self, count: usize, timeout: Duration) -> Vec<RecordedRequest> {
        let deadline = Instant::now() + timeout;
        loop {
            let requests = self.requests();
            if requests.len() >= count || Instant::now() >= deadline {
                return requests;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for FakeLlm {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
    }
}

fn next_serial() -> u64 {
    use std::sync::atomic::AtomicU64;
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    SERIAL.fetch_add(1, Ordering::Relaxed)
}

fn handle_connection(mut stream: TcpStream, state: Arc<Inner>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Some(request) = read_request(&mut stream) else {
        return;
    };
    let (method, path, body_text) = request;
    let body: Value = serde_json::from_str(&body_text).unwrap_or(Value::Null);
    let record = RecordedRequest {
        path: path.clone(),
        messages: body["messages"].as_array().cloned().unwrap_or_default(),
        tools: body["tools"]
            .as_array()
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|tool| {
                        tool["function"]["name"]
                            .as_str()
                            .or_else(|| tool["name"].as_str())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default(),
        model: body["model"].as_str().map(str::to_string),
        max_tokens: body["max_tokens"].as_u64(),
        temperature: body["temperature"].as_f64(),
        cache_mode: body["cache_mode"]
            .as_str()
            .or_else(|| body["cache"].as_str())
            .map(str::to_string),
        stream: body["stream"].as_bool(),
        body,
    };
    state
        .requests
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(record);

    if method != "POST" || !path.ends_with("/chat/completions") {
        let _ = write_json_error(&mut stream, 404, "not found");
        return;
    }

    let reply = state
        .script
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .pop_front();
    match reply {
        Some(reply) => serve_reply(&mut stream, reply),
        None => {
            let _ = write_json_error(&mut stream, 500, "script exhausted");
        }
    }
}

fn serve_reply(stream: &mut TcpStream, reply: Reply) {
    match reply {
        Reply::Delayed { delay_ms, inner } => {
            thread::sleep(Duration::from_millis(delay_ms));
            serve_reply(stream, *inner);
        }
        Reply::Error { status, message } => {
            let _ = write_json_error(stream, status, &message);
        }
        Reply::NoReply => {
            // Close the connection without writing any bytes.
        }
        Reply::EarlyClose {
            chunks,
            chunk_delay_ms,
        } => {
            let _ = write_sse_headers(stream);
            let _ = write_content_chunks(stream, &chunks, chunk_delay_ms);
            // No finish chunk and no [DONE]: the stream closes early.
        }
        Reply::Text {
            chunks,
            chunk_delay_ms,
        } => {
            if write_sse_headers(stream).is_err() {
                return;
            }
            if write_content_chunks(stream, &chunks, chunk_delay_ms).is_err() {
                return;
            }
            let _ = write_sse_frame(
                stream,
                &json!({
                    "choices": [{"delta": {}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 3, "completion_tokens": 2}
                }),
            );
            let _ = stream.write_all(b"data: [DONE]\n\n");
            let _ = stream.flush();
        }
        Reply::ToolCalls {
            text,
            calls,
            chunk_delay_ms,
        } => {
            if write_sse_headers(stream).is_err() {
                return;
            }
            if let Some(text) = text {
                if write_content_chunks(stream, &[text], chunk_delay_ms).is_err() {
                    return;
                }
            }
            let tool_calls: Vec<Value> = calls
                .iter()
                .enumerate()
                .map(|(index, call)| {
                    json!({
                        "index": index,
                        "id": call.id,
                        "type": "function",
                        "function": {
                            "name": call.name,
                            "arguments": call.arguments
                        }
                    })
                })
                .collect();
            if write_sse_frame(
                stream,
                &json!({
                    "choices": [{
                        "delta": {"tool_calls": tool_calls},
                        "finish_reason": null
                    }]
                }),
            )
            .is_err()
            {
                return;
            }
            let _ = write_sse_frame(
                stream,
                &json!({
                    "choices": [{"delta": {}, "finish_reason": "tool_calls"}],
                    "usage": {"prompt_tokens": 3, "completion_tokens": 2}
                }),
            );
            let _ = stream.write_all(b"data: [DONE]\n\n");
            let _ = stream.flush();
        }
    }
}

fn write_sse_headers(stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(
        b"HTTP/1.0 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
    )?;
    stream.flush()
}

fn write_content_chunks(
    stream: &mut TcpStream,
    chunks: &[String],
    chunk_delay_ms: u64,
) -> std::io::Result<()> {
    for chunk in chunks {
        if chunk_delay_ms > 0 {
            thread::sleep(Duration::from_millis(chunk_delay_ms));
        }
        write_sse_frame(
            stream,
            &json!({
                "choices": [{
                    "delta": {"content": chunk},
                    "finish_reason": null
                }]
            }),
        )?;
    }
    Ok(())
}

fn write_sse_frame(stream: &mut TcpStream, value: &Value) -> std::io::Result<()> {
    stream.write_all(format!("data: {value}\n\n").as_bytes())?;
    stream.flush()
}

fn write_json_error(stream: &mut TcpStream, status: u16, message: &str) -> std::io::Result<()> {
    let body = json!({
        "error": {
            "message": message,
            "type": "server_error",
        }
    })
    .to_string();
    let reason = match status {
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    stream.write_all(
        format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )?;
    stream.flush()
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
    let mut buffer = Vec::new();
    let mut header_end = None;
    let mut content_length = 0usize;
    let mut chunk = [0u8; 4096];
    loop {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if header_end.is_none() {
            if let Some(position) = find_bytes(&buffer, b"\r\n\r\n") {
                header_end = Some(position + 4);
                let headers = String::from_utf8_lossy(&buffer[..position]);
                for line in headers.lines() {
                    let lower = line.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        content_length = value.trim().parse().unwrap_or(0);
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if buffer.len() >= end + content_length {
                break;
            }
        }
    }
    let end = header_end?;
    let headers = String::from_utf8_lossy(&buffer[..end - 4]);
    let request_line = headers.lines().next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let body = String::from_utf8_lossy(&buffer[end..buffer.len().min(end + content_length)])
        .to_string();
    Some((method, path, body))
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
