//! The `request` tool: bounded delegation to a configured model profile.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mm_llm::{
    CacheMode, DeltaSink, LlmError, LlmRequest, LlmResponse, Message, ProviderToolCall, Purpose,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::config::TalkConfig;
use crate::error::TalkError;
use crate::llm::build_llm;
use crate::request::resolve_profile;
use crate::runtime::{LlmComplete, TaskId, TaskKind, ToolResult};
use crate::tasks::registry::TaskRegistry;
use crate::tasks::request_file::RequestSpec;

pub const MAX_TASK_BYTES: usize = 8 * 1024;
pub const MAX_CONTEXT_BYTES: usize = 32 * 1024;
pub const MAX_OUTPUT_SPEC_BYTES: usize = 1024;
pub const MAX_REQUEST_JSON_BYTES: usize = 48 * 1024;
const RESULT_TRUNCATION_MARKER: &str = "\n[result truncated]";

#[derive(Debug, Clone)]
struct RequestArgs {
    task: String,
    context: String,
    output: Option<String>,
    model: Option<String>,
}

/// Requests delegated work to a configured model profile with bounded depth,
/// input, output, timeout, and cancellation.
pub struct RequestTool {
    config: TalkConfig,
    tasks: Arc<TaskRegistry>,
    llm_overrides: Mutex<HashMap<String, Arc<dyn LlmComplete>>>,
}

impl std::fmt::Debug for RequestTool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RequestTool")
            .field("max_depth", &self.config.request.max_depth)
            .finish_non_exhaustive()
    }
}

impl RequestTool {
    #[must_use]
    pub fn new(config: TalkConfig, tasks: Arc<TaskRegistry>) -> Self {
        Self {
            config,
            tasks,
            llm_overrides: Mutex::new(HashMap::new()),
        }
    }

    /// Override the LLM face for one profile name. Used by tests and fault
    /// injection. Production builds the OpenAI-compatible client from config.
    #[must_use]
    pub fn with_llm_for(self, profile: impl Into<String>, llm: Arc<dyn LlmComplete>) -> Self {
        if let Ok(mut overrides) = self.llm_overrides.lock() {
            overrides.insert(profile.into(), llm);
        }
        self
    }

    /// Execute the public tool input at depth 0.
    pub fn execute_request(&self, arguments: &str, deadline: Option<Instant>) -> ToolResult {
        self.execute_with(arguments, deadline, 0, None, None)
    }

    /// Execute the request tool with task-tree context.
    pub fn execute_with(
        &self,
        arguments: &str,
        deadline: Option<Instant>,
        depth_used: usize,
        parent_id: Option<&TaskId>,
        session_id: Option<&str>,
    ) -> ToolResult {
        let max_depth = self.config.request.max_depth;
        if depth_used >= max_depth {
            return failure(
                "depth_limit",
                &format!("request depth limit reached (max_depth {max_depth})"),
            );
        }
        let args = match parse_args(arguments, self.config.request.max_context_bytes) {
            Ok(args) => args,
            Err(error) => return failure("invalid_request", &error),
        };
        let name = clip_text(&args.task.replace(['\n', '\r'], " "), 120);
        let model_hint = args
            .model
            .as_deref()
            .or(Some(self.config.request.model.as_str()));
        let task_id = match self.tasks.create_full(
            TaskKind::Request,
            name,
            session_id,
            parent_id,
            None,
            model_hint,
            false,
        ) {
            Ok(id) => id,
            Err(error) => return failure("request_failed", &error.to_string()),
        };
        let _ = self.tasks.start(&task_id);
        self.run_task(&task_id, &args, depth_used, deadline, None)
    }

    /// Run a parsed request file for a task the scheduler already created.
    pub fn run_existing_task(
        &self,
        task_id: &TaskId,
        spec: &RequestSpec,
        depth_used: usize,
        timeout_override: Option<Duration>,
    ) -> ToolResult {
        let args = RequestArgs {
            task: spec.prompt.clone(),
            context: String::new(),
            output: spec.output.clone(),
            model: spec.model.clone(),
        };
        let _ = self.tasks.start(task_id);
        self.run_task(task_id, &args, depth_used, None, timeout_override)
    }

    fn run_task(
        &self,
        task_id: &TaskId,
        args: &RequestArgs,
        depth_used: usize,
        deadline: Option<Instant>,
        timeout_override: Option<Duration>,
    ) -> ToolResult {
        let token = self.tasks.token(task_id);
        if token.as_ref().is_some_and(CancellationToken::is_cancelled) {
            return failure("cancelled", "request was cancelled");
        }
        let profile = match resolve_profile(&self.config, args.model.as_deref()) {
            Ok(profile) => profile,
            Err(error) => {
                let _ = self.tasks.fail(task_id, "request_failed", &error);
                return failure("request_failed", &error);
            }
        };
        let llm = match self.llm_for(&profile.name, &profile) {
            Ok(llm) => llm,
            Err(error) => {
                let _ = self.tasks.fail(task_id, "request_failed", &error);
                return failure("request_failed", &error);
            }
        };
        let timeout = timeout_override
            .unwrap_or_else(|| Duration::from_secs(self.config.request.timeout_seconds.max(1)));
        let deadline = match deadline {
            Some(outer) => {
                let now = Instant::now();
                if outer <= now {
                    let _ = self.tasks.fail(task_id, "timeout", "request deadline expired");
                    return failure("timeout", "request deadline expired");
                }
                Some(outer.min(now + timeout))
            }
            None => Some(Instant::now() + timeout),
        };

        let mut messages = vec![
            Message::system(
                "You are a delegated model. Answer only the task in the user message. \
                 Do not assume access to the outer conversation, data store, or tools. \
                 Return a concise result for the requesting model to review.",
            ),
            Message::user(build_user_prompt(args)),
        ];
        let allow_nested =
            self.config.request.allow_tools && depth_used + 1 < self.config.request.max_depth;
        let max_steps = if allow_nested { 4 } else { 1 };
        let mut final_text = String::new();

        for step in 0..max_steps {
            if token.as_ref().is_some_and(CancellationToken::is_cancelled) {
                return failure("cancelled", "request was cancelled");
            }
            let mut request = LlmRequest::new(Purpose::Converse, messages.clone())
                .with_model(profile.model.clone())
                .with_cache(CacheMode::Bypass)
                .with_max_tokens(profile.max_tokens);
            request.temperature = profile.temperature;
            if allow_nested {
                request = request.with_tools(vec![crate::tools::request::request_tool_schema()]);
            }
            let outcome = complete_blocking(
                llm.clone(),
                request.clone(),
                token.clone(),
                deadline,
            );
            let (response, streamed) = match outcome {
                Ok(value) => value,
                Err(BlockError::Cancel) => {
                    return failure("cancelled", "request was cancelled");
                }
                Err(BlockError::Timeout) => {
                    let _ = self.tasks.fail(task_id, "timeout", "request timed out");
                    return failure("timeout", "request timed out");
                }
                Err(BlockError::Llm(error)) => {
                    let code = if matches!(error, LlmError::Timeout(_)) {
                        "timeout"
                    } else {
                        "request_failed"
                    };
                    let message = error.to_string();
                    let _ = self.tasks.fail(task_id, code, &message);
                    return failure(code, &message);
                }
                Err(BlockError::Join(message)) => {
                    let _ = self.tasks.fail(task_id, "request_failed", &message);
                    return failure("request_failed", &message);
                }
            };
            let text = if response.text.is_empty() {
                streamed
            } else {
                response.text.clone()
            };
            if response.tool_calls.is_empty() {
                final_text = text;
                break;
            }
            let calls: Vec<ProviderToolCall> = response.tool_calls.clone();
            if step + 1 >= max_steps {
                let message = "delegated model exceeded the nested tool step limit";
                let _ = self.tasks.fail(task_id, "request_failed", message);
                return failure("request_failed", message);
            }
            let mut tool_messages = Vec::new();
            for call in &calls {
                if call.name != "request" {
                    let message = format!(
                        "delegated models may only call request, not `{}`",
                        call.name
                    );
                    let _ = self.tasks.fail(task_id, "request_failed", &message);
                    return failure("request_failed", &message);
                }
                let nested = self.execute_with(
                    &call.arguments,
                    deadline,
                    depth_used + 1,
                    Some(task_id),
                    None,
                );
                let content = if nested.ok {
                    nested.stdout
                } else {
                    nested.error
                };
                tool_messages.push((call.id.clone(), call.name.clone(), content));
            }
            messages.push(Message::assistant_calls(text, calls));
            for (id, name, content) in tool_messages {
                messages.push(Message::tool(id, name, content));
            }
        }

        if token.as_ref().is_some_and(CancellationToken::is_cancelled) {
            return failure("cancelled", "request was cancelled");
        }
        if final_text.trim().is_empty() {
            let message = "delegated model returned no visible text";
            let _ = self.tasks.fail(task_id, "request_failed", message);
            return failure("request_failed", message);
        }
        let clipped = clip_text(&final_text, self.result_limit());
        let result_text = format!("REQUEST: completed\n\nSUMMARY:\n{clipped}");
        let final_result = clip_text(&result_text, self.result_limit());
        let _ = self.tasks.complete(task_id, &clipped);
        ToolResult::success(final_result)
    }

    fn result_limit(&self) -> usize {
        self.config
            .agent
            .tool_output_bytes
            .min(self.config.agent.max_tool_result_chars)
            .max(64)
    }

    fn llm_for(
        &self,
        profile_name: &str,
        profile: &crate::request::ResolvedProfile,
    ) -> Result<Arc<dyn LlmComplete>, String> {
        {
            let overrides = self
                .llm_overrides
                .lock()
                .map_err(|_| "request LLM override lock is poisoned".to_string())?;
            if let Some(llm) = overrides.get(profile_name) {
                return Ok(llm.clone());
            }
            if let Some(llm) = overrides.get("*") {
                return Ok(llm.clone());
            }
        }
        build_llm(
            profile.api_base.clone(),
            &profile.api_key_env,
            profile.idle_timeout_ms,
        )
        .map_err(|error| error.to_string())
    }
}

fn build_user_prompt(args: &RequestArgs) -> String {
    let mut prompt = format!("TASK:\n{}\n", args.task);
    if !args.context.is_empty() {
        prompt.push_str("\nCONTEXT:\n");
        prompt.push_str(&args.context);
        prompt.push('\n');
    }
    if let Some(output) = &args.output {
        prompt.push_str("\nOUTPUT:\n");
        prompt.push_str(output);
        prompt.push('\n');
    }
    prompt
}

fn parse_args(arguments: &str, max_context_bytes: usize) -> Result<RequestArgs, String> {
    if arguments.len() > MAX_REQUEST_JSON_BYTES {
        return Err(format!(
            "request JSON is too large ({} bytes; limit {MAX_REQUEST_JSON_BYTES})",
            arguments.len()
        ));
    }
    let value: Value =
        serde_json::from_str(arguments).map_err(|error| format!("arguments are not JSON: {error}"))?;
    let Some(object) = value.as_object() else {
        return Err("request arguments must be a JSON object".into());
    };
    for key in object.keys() {
        if !matches!(key.as_str(), "task" | "context" | "output" | "model") {
            return Err(format!("unknown request field `{key}`"));
        }
    }
    let task = object
        .get("task")
        .and_then(Value::as_str)
        .ok_or_else(|| "request needs a string field `task`".to_string())?;
    if task.trim().is_empty() {
        return Err("request `task` must not be empty".into());
    }
    if task.len() > MAX_TASK_BYTES {
        return Err(format!(
            "request `task` is {} bytes (limit {MAX_TASK_BYTES})",
            task.len()
        ));
    }
    let context = object
        .get("context")
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| "request `context` must be a string".to_string())
        })
        .transpose()?
        .unwrap_or("");
    if context.len() > MAX_CONTEXT_BYTES {
        return Err(format!(
            "request `context` is {} bytes (limit {MAX_CONTEXT_BYTES})",
            context.len()
        ));
    }
    let context_limit = max_context_bytes.min(MAX_CONTEXT_BYTES).min(context.len());
    let context = if context.len() > context_limit {
        let marker = "\n[context clipped]";
        if context_limit <= marker.len() {
            String::new()
        } else {
            let mut end = context_limit - marker.len();
            while end > 0 && !context.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}{}", &context[..end], marker)
        }
    } else {
        context.to_string()
    };
    let output = object
        .get("output")
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| "request `output` must be a string".to_string())
                .map(str::to_string)
        })
        .transpose()?;
    if let Some(output) = &output {
        if output.len() > MAX_OUTPUT_SPEC_BYTES {
            return Err(format!(
                "request `output` is {} bytes (limit {MAX_OUTPUT_SPEC_BYTES})",
                output.len()
            ));
        }
    }
    let model = object
        .get("model")
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| "request `model` must be a string".to_string())
                .map(str::to_string)
        })
        .transpose()?;
    if model.as_deref().is_some_and(|value| value.trim().is_empty()) {
        return Err("request `model` must not be empty".into());
    }
    Ok(RequestArgs {
        task: task.to_string(),
        context,
        output,
        model,
    })
}

enum BlockError {
    Cancel,
    Timeout,
    Llm(LlmError),
    Join(String),
}

#[derive(Default)]
struct GatherSink {
    text: String,
}

impl DeltaSink for GatherSink {
    fn delta(&mut self, delta: &str) {
        self.text.push_str(delta);
    }
}

fn complete_blocking(
    llm: Arc<dyn LlmComplete>,
    request: LlmRequest,
    token: Option<CancellationToken>,
    deadline: Option<Instant>,
) -> Result<(LlmResponse, String), BlockError> {
    let join = std::thread::spawn(move || -> Result<(LlmResponse, String), BlockError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| BlockError::Join(format!("cannot start request runtime: {error}")))?;
        runtime.block_on(async move {
            let mut sink = GatherSink::default();
            let call = llm.complete_stream(&request, &mut sink);
            let (response_result, sink) = match (token, deadline) {
                (Some(token), Some(deadline)) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    tokio::select! {
                        biased;
                        _ = token.cancelled() => return Err(BlockError::Cancel),
                        outcome = tokio::time::timeout(remaining, call) => {
                            match outcome {
                                Ok(result) => (result, sink),
                                Err(_) => return Err(BlockError::Timeout),
                            }
                        }
                    }
                }
                (Some(token), None) => {
                    tokio::select! {
                        biased;
                        _ = token.cancelled() => return Err(BlockError::Cancel),
                        result = call => (result, sink),
                    }
                }
                (None, Some(deadline)) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    match tokio::time::timeout(remaining, call).await {
                        Ok(result) => (result, sink),
                        Err(_) => return Err(BlockError::Timeout),
                    }
                }
                (None, None) => (call.await, sink),
            };
            match response_result {
                Ok(response) => Ok((response, sink.text)),
                Err(error) => Err(BlockError::Llm(error)),
            }
        })
    });
    join.join()
        .map_err(|_| BlockError::Join("request model thread panicked".into()))?
}

/// Clip text to a byte budget with a clear marker.
#[must_use]
pub fn clip_text(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    if limit <= RESULT_TRUNCATION_MARKER.len() {
        let mut end = limit;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        return text[..end].to_string();
    }
    let keep = limit - RESULT_TRUNCATION_MARKER.len();
    let mut end = keep;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", &text[..end], RESULT_TRUNCATION_MARKER)
}

fn failure(code: &str, message: &str) -> ToolResult {
    ToolResult::failure(format!(
        "REQUEST: failed\n\nCODE: {code}\nMESSAGE: {message}"
    ))
}

/// Build a clear failure for a failed request task update.
#[must_use]
pub fn request_error(code: &str, message: &str) -> TalkError {
    TalkError::Task(format!("{code}: {message}"))
}
