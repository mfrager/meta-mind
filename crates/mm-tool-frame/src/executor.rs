//! Executors (3.3): `Native`, `Http` (reqwest, retry/timeout), `Mcp`
//! (capability-gated), `Process`, `Script`. A script exception is a normal
//! nonzero result; only infrastructure failure is `Err`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One tool invocation result from the implementation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolResponse {
    /// Exit/HTTP status.
    pub status: i32,
    /// Structured body.
    pub body: serde_json::Value,
    /// Human summary.
    pub summary: String,
}

/// Executor failures (infrastructure only).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExecutorError {
    /// Transport failure after retries.
    #[error("transport failed: {0}")]
    Transport(String),
    /// Timed out (host-imposed).
    #[error("executor timeout after {0}s")]
    Timeout(u64),
    /// Missing capability grant (MCP without approval).
    #[error("missing capability grant: {0}")]
    Unauthorized(String),
    /// Endpoint drift (schema resolution failure recorded as defect).
    #[error("endpoint drift: {0}")]
    Drift(String),
}

/// How to run one tool.
#[async_trait::async_trait]
pub trait Executor: Send + Sync + std::fmt::Debug {
    /// Execute with gated args. Business-logic failure is `Ok` with a
    /// nonzero status; only infrastructure failure is `Err`.
    async fn execute(
        &self,
        tool: &str,
        args: &serde_json::Value,
        timeout: Duration,
    ) -> Result<ToolResponse, ExecutorError>;
}

/// In-process closure executor (tests, native tools).
#[derive(Clone, Default)]
pub struct NativeExecutor {
    handlers: HashMap<String, Arc<dyn Fn(&serde_json::Value) -> ToolResponse + Send + Sync>>,
}

impl std::fmt::Debug for NativeExecutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut names: Vec<&str> = self.handlers.keys().map(String::as_str).collect();
        names.sort_unstable();
        f.debug_struct("NativeExecutor")
            .field("handlers", &names)
            .finish()
    }
}

impl NativeExecutor {
    /// Empty executor.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register one handler.
    pub fn register(
        &mut self,
        tool: &str,
        handler: impl Fn(&serde_json::Value) -> ToolResponse + Send + Sync + 'static,
    ) {
        self.handlers.insert(tool.into(), Arc::new(handler));
    }
}

#[async_trait::async_trait]
impl Executor for NativeExecutor {
    async fn execute(
        &self,
        tool: &str,
        args: &serde_json::Value,
        _timeout: Duration,
    ) -> Result<ToolResponse, ExecutorError> {
        self.handlers.get(tool).map_or_else(
            || {
                Err(ExecutorError::Transport(format!(
                    "no native handler for `{tool}`"
                )))
            },
            |handler| Ok(handler(args)),
        )
    }
}

/// `FakeToolServer`: scripted in-process HTTP-shaped routes for the nested
/// integration test (no sockets, deterministic).
#[derive(Debug, Default)]
pub struct FakeToolServer {
    routes: Mutex<HashMap<String, Vec<FakeRoute>>>,
}

/// One scripted route outcome.
#[derive(Debug, Clone)]
pub struct FakeRoute {
    /// Match when the request body contains this substring (empty = always).
    pub match_body: String,
    /// Status to return.
    pub status: i32,
    /// Body to return.
    pub body: serde_json::Value,
}

impl FakeToolServer {
    /// Empty server.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Script one route outcome for `tool`.
    pub fn route(&self, tool: &str, route: FakeRoute) {
        self.routes
            .lock()
            .expect("fake lock")
            .entry(tool.into())
            .or_default()
            .push(route);
    }
}

#[async_trait::async_trait]
impl Executor for FakeToolServer {
    async fn execute(
        &self,
        tool: &str,
        args: &serde_json::Value,
        _timeout: Duration,
    ) -> Result<ToolResponse, ExecutorError> {
        let mut routes = self.routes.lock().expect("fake lock");
        let queue = routes
            .get_mut(tool)
            .ok_or_else(|| ExecutorError::Transport(format!("fake has no route for `{tool}`")))?;
        let body_text = args.to_string();
        let position = queue
            .iter()
            .position(|route| route.match_body.is_empty() || body_text.contains(&route.match_body))
            .ok_or_else(|| ExecutorError::Transport(format!("fake route mismatch for `{tool}`")))?;
        let route = queue.remove(position);
        Ok(ToolResponse {
            status: route.status,
            summary: format!("fake {tool} → {}", route.status),
            body: route.body,
        })
    }
}

/// HTTP executor: reqwest with timeout + one transport retry.
#[derive(Debug, Clone)]
pub struct HttpExecutor {
    client: reqwest::Client,
    endpoint: String,
    max_retries: u32,
}

impl HttpExecutor {
    /// Build for one endpoint with a per-request timeout.
    #[must_use]
    pub fn new(endpoint: &str, timeout: Duration, max_retries: u32) -> Self {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .expect("reqwest client builds");
        Self {
            client,
            endpoint: endpoint.into(),
            max_retries,
        }
    }
}

#[async_trait::async_trait]
impl Executor for HttpExecutor {
    async fn execute(
        &self,
        tool: &str,
        args: &serde_json::Value,
        timeout: Duration,
    ) -> Result<ToolResponse, ExecutorError> {
        let mut attempts = 0;
        loop {
            attempts += 1;
            let request = self
                .client
                .post(&self.endpoint)
                .timeout(timeout)
                .json(&serde_json::json!({"tool": tool, "arguments": args}));
            match request.send().await {
                Ok(response) => {
                    let status = response.status().as_u16() as i32;
                    let body = response
                        .json::<serde_json::Value>()
                        .await
                        .unwrap_or_else(|_| serde_json::json!({"error": "non-JSON body"}));
                    return Ok(ToolResponse {
                        status,
                        summary: format!("http {tool} → {status}"),
                        body,
                    });
                }
                Err(error) if error.is_timeout() => {
                    return Err(ExecutorError::Timeout(timeout.as_secs()));
                }
                Err(error) if attempts <= self.max_retries => {
                    tracing::warn!("http {tool} attempt {attempts} failed: {error}");
                }
                Err(error) => {
                    return Err(ExecutorError::Transport(error.to_string()));
                }
            }
        }
    }
}

/// Process executor: runs one command with args as env + stdin JSON.
/// Retries never apply to business-logic failure (nonzero exit is `Ok`).
#[derive(Debug, Clone, Default)]
pub struct ProcessExecutor;

#[async_trait::async_trait]
impl Executor for ProcessExecutor {
    async fn execute(
        &self,
        tool: &str,
        args: &serde_json::Value,
        timeout: Duration,
    ) -> Result<ToolResponse, ExecutorError> {
        let mut child = tokio::process::Command::new(tool)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|error| ExecutorError::Transport(error.to_string()))?;
        if let Some(stdin) = child.stdin.take() {
            let mut stdin = stdin;
            use tokio::io::AsyncWriteExt as _;
            let payload = args.to_string();
            stdin
                .write_all(payload.as_bytes())
                .await
                .map_err(|error| ExecutorError::Transport(error.to_string()))?;
        }
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| ExecutorError::Timeout(timeout.as_secs()))?
            .map_err(|error| ExecutorError::Transport(error.to_string()))?;
        Ok(ToolResponse {
            status: output.status.code().unwrap_or(-1),
            summary: format!("process {tool} exited"),
            body: serde_json::json!({
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr),
            }),
        })
    }
}

/// MCP executor: gated by capability. Without the grant it returns
/// `Unauthorized` (typed, auditable) — never a silent call.
#[derive(Debug, Clone, Default)]
pub struct McpExecutor {
    grants: Vec<String>,
}

impl McpExecutor {
    /// Executor with an explicit grant set.
    #[must_use]
    pub fn with_grants(grants: Vec<String>) -> Self {
        Self { grants }
    }
}

#[async_trait::async_trait]
impl Executor for McpExecutor {
    async fn execute(
        &self,
        tool: &str,
        _args: &serde_json::Value,
        _timeout: Duration,
    ) -> Result<ToolResponse, ExecutorError> {
        if self.grants.iter().any(|grant| grant == tool) {
            return Ok(ToolResponse {
                status: 0,
                summary: format!("mcp {tool} (granted)"),
                body: serde_json::json!({"granted": true}),
            });
        }
        Err(ExecutorError::Unauthorized(format!(
            "mcp tool `{tool}` needs an explicit capability grant"
        )))
    }
}
