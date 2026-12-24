//! The Talk turn loop: prompt, model stream, tool calls, persistence, events.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use mm_llm::{
    CacheMode, DeltaSink, LlmError, LlmRequest, Message, ProviderToolCall, Purpose, Role,
};
use ulid::Ulid;

use crate::error::TalkError;
use crate::tools::tool_command_summary;
use crate::tools::{frame_control_schema, tool_schemas};
use crate::runtime::{
    AgentManage, AgentTurnInput, ContextManage, ConversationHistory, FramesManage, LlmComplete,
    PromptAssemble, TaskId, TaskKind, ToolResult, ToolsExecute, TurnEvent, TurnEventFn,
};
use crate::tasks::TaskRegistry;
use crate::timing;

/// Maximum characters of a tool result shown in the server log.
const TOOL_LOG_EXCERPT_CHARS: usize = 300;

pub struct AgentService {
    prompt: Arc<dyn PromptAssemble>,
    history: Arc<dyn ConversationHistory>,
    context: Option<Arc<dyn ContextManage>>,
    frames: Option<Arc<dyn FramesManage>>,
    llm: Arc<dyn LlmComplete>,
    tools: Arc<dyn ToolsExecute>,
    model: String,
    max_steps: usize,
    max_tool_calls: usize,
    turn_timeout: Duration,
    max_tokens: u32,
    temperature: f32,
    tasks: Option<Arc<TaskRegistry>>,
    max_tool_result_chars: usize,
    ids: Mutex<ulid::Generator>,
}

impl AgentService {
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        prompt: Arc<dyn PromptAssemble>,
        history: Arc<dyn ConversationHistory>,
        llm: Arc<dyn LlmComplete>,
        tools: Arc<dyn ToolsExecute>,
        model: String,
        max_steps: usize,
        max_tool_calls: usize,
        turn_timeout: Duration,
        max_tokens: u32,
        temperature: f32,
    ) -> Self {
        Self {
            prompt,
            history,
            context: None,
            frames: None,
            llm,
            tools,
            model,
            max_steps,
            max_tool_calls,
            turn_timeout,
            max_tokens,
            temperature,
            tasks: None,
            max_tool_result_chars: usize::MAX,
            ids: Mutex::new(ulid::Generator::new()),
        }
    }

    /// Attach the Ogham context face for Ogham-managed conversation history.
    #[must_use]
    pub fn with_context(mut self, context: Arc<dyn ContextManage>) -> Self {
        self.context = Some(context);
        self
    }

    /// Attach the frame face for hidden frame control updates.
    #[must_use]
    pub fn with_frames(mut self, frames: Arc<dyn FramesManage>) -> Self {
        self.frames = Some(frames);
        self
    }

    /// Attach the shared task registry so turns and tool calls create tasks.
    #[must_use]
    pub fn with_tasks(mut self, tasks: Arc<TaskRegistry>) -> Self {
        self.tasks = Some(tasks);
        self
    }

    /// Clip tool output before it enters events, history, or Ogham context.
    #[must_use]
    pub fn with_tool_result_chars(mut self, limit: usize) -> Self {
        self.max_tool_result_chars = limit.max(1);
        self
    }

    fn next_id(&self) -> String {
        let mut generator = self
            .ids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let id: Ulid = generator
            .generate()
            .unwrap_or_else(|_| Ulid::from_datetime(std::time::SystemTime::now()));
        id.to_string().to_ascii_lowercase()
    }

    async fn run_inner(
        &self,
        session_id: &str,
        turn_id: Option<String>,
        input: &AgentTurnInput,
        cancel: Option<Arc<AtomicBool>>,
        emit: &mut (dyn FnMut(TurnEvent) + Send),
    ) -> Vec<TurnEvent> {
        let turn_id = turn_id.unwrap_or_else(|| self.next_id());
        let ephemeral_key = if self.context.is_some() && input.history.is_some() {
            Some(format!("{session_id}#client-{turn_id}"))
        } else {
            None
        };
        let turn_task = self.tasks.as_ref().and_then(|tasks| {
            let name: String = input.message.chars().take(80).collect();
            let id = tasks
                .create_full(TaskKind::Turn, name, Some(session_id), None, None, None, false)
                .ok()?;
            let _ = tasks.start(&id);
            Some(id)
        });
        let events = self
            .run_loop(
                session_id,
                Some(turn_id),
                input,
                ephemeral_key.as_deref(),
                cancel,
                emit,
                turn_task.as_ref(),
            )
            .await;
        if let (Some(tasks), Some(id)) = (&self.tasks, &turn_task) {
            match events.last() {
                Some(TurnEvent::TurnCompleted { text, .. }) => {
                    let _ = tasks.complete(id, text);
                }
                Some(TurnEvent::TurnCancelled { reason }) => {
                    let _ = tasks.cancel_with_reason(id, Some(reason));
                }
                Some(TurnEvent::TurnFailed { code, message }) => {
                    let _ = tasks.fail(id, code, message);
                }
                _ => {
                    let _ = tasks.cancel_with_reason(id, Some("turn ended"));
                }
            }
        }
        if let (Some(context), Some(key)) = (&self.context, ephemeral_key) {
            let _ = context.reset_session(&key);
        }
        events
    }

    async fn run_loop(
        &self,
        session_id: &str,
        turn_id: Option<String>,
        input: &AgentTurnInput,
        ephemeral_key: Option<&str>,
        cancel: Option<Arc<AtomicBool>>,
        emit: &mut (dyn FnMut(TurnEvent) + Send),
        turn_task: Option<&TaskId>,
    ) -> Vec<TurnEvent> {
        let turn_id = turn_id.unwrap_or_else(|| self.next_id());
        let deadline = Instant::now() + self.turn_timeout;
        let message = input.message.as_str();
        let max_tokens = input.max_tokens.unwrap_or(self.max_tokens);
        let temperature = input.temperature.unwrap_or(self.temperature);
        let mut visible_text = String::new();
        let mut events = Vec::new();
        macro_rules! push {
            ($event:expr) => {{
                let event = $event;
                emit(event.clone());
                events.push(event);
            }};
        }

        push!(TurnEvent::TurnStarted {
            session_id: session_id.to_string(),
            turn_id: turn_id.clone(),
        });

        if is_cancelled(&cancel) {
            push!(TurnEvent::TurnCancelled {
                reason: "cancelled".into(),
            });
            return events;
        }

        let context_key: Option<String> = self
            .context
            .as_ref()
            .map(|_| ephemeral_key.unwrap_or(session_id).to_string());
        let mut messages = if let (Some(context), Some(key)) = (&self.context, &context_key) {
            let prepared: Result<(), TalkError> = async {
                match &input.history {
                    Some(history) => context.begin_client_history(key, history).await?,
                    None => context.load_session(session_id).await?,
                }
                context
                    .push_message(key, "user", message, None, None)
                    .await?;
                Ok(())
            }
            .await;
            if let Err(error) = prepared {
                push!(TurnEvent::TurnFailed {
                    code: failure_code(&error).into(),
                    message: error.to_string(),
                });
                return events;
            }
            match self.prompt.assemble_context_for(session_id, key) {
                Ok(messages) => messages,
                Err(error) => {
                    push!(TurnEvent::TurnFailed {
                        code: failure_code(&error).into(),
                        message: error.to_string(),
                    });
                    return events;
                }
            }
        } else {
            match &input.history {
                Some(history) => self.prompt.assemble_history(history, message),
                None => match self.prompt.assemble(session_id, message) {
                    Ok(messages) => messages,
                    Err(error) => {
                        push!(TurnEvent::TurnFailed {
                            code: failure_code(&error).into(),
                            message: error.to_string(),
                        });
                        return events;
                    }
                },
            }
        };

        if let Err(error) =
            self.history
                .append_message(session_id, "user", message, None, None)
        {
            push!(TurnEvent::TurnFailed {
                code: "persistence".into(),
                message: error.to_string(),
            });
            return events;
        }

        let mut total_tool_calls = 0usize;

        for step in 1..=self.max_steps {
            if is_cancelled(&cancel) {
                push!(TurnEvent::TurnCancelled {
                    reason: "cancelled".into(),
                });
                return events;
            }
            if Instant::now() >= deadline {
                push!(TurnEvent::TurnFailed {
                    code: "timeout".into(),
                    message: "turn deadline expired".into(),
                });
                return events;
            }

            if let (Some(context), Some(key)) = (&self.context, &context_key) {
                if let Err(error) = context.compact(key).await {
                    push!(TurnEvent::TurnFailed {
                        code: failure_code(&error).into(),
                        message: error.to_string(),
                    });
                    return events;
                }
                messages = match self.prompt.assemble_context_for(session_id, key) {
                    Ok(messages) => messages,
                    Err(error) => {
                        push!(TurnEvent::TurnFailed {
                            code: failure_code(&error).into(),
                            message: error.to_string(),
                        });
                        return events;
                    }
                };
            } else if self.frames.is_some() {
                // Refresh the dynamic overlay so a frame change from an earlier
                // step is visible before the next model call.
                if let Some(overlay) = self.prompt.dynamic_overlay(session_id) {
                    if let Some(position) = messages
                        .iter()
                        .rposition(|message| message.role == Role::System)
                    {
                        if position > 0 {
                            messages[position] = Message::system(overlay);
                        }
                    }
                }
            }

            let mut request_tools = tool_schemas();
            if self.frames.is_some() {
                request_tools.push(frame_control_schema());
            }
            let mut request = LlmRequest::new(Purpose::Converse, messages.clone())
                .with_model(self.model.clone())
                .with_cache(CacheMode::Bypass)
                .with_max_tokens(max_tokens)
                .with_tools(request_tools);
            request.temperature = temperature;

            let mut interrupted = None;
            timing::log_current(
                "start LLM",
                format!("turn={turn_id} step={step} messages={}", messages.len()),
            );
            let before_text_len = visible_text.len();
            let call_result = {
                let mut sink = EventSink {
                    events: &mut events,
                    emit,
                    visible_text: &mut visible_text,
                };
                tokio::select! {
                    biased;
                    outcome = self.llm.complete_stream(&request, &mut sink) => Some(outcome),
                    reason = wait_interrupt(cancel.clone(), deadline) => {
                        interrupted = Some(reason);
                        None
                    }
                }
            };
            if call_result.is_some() {
                timing::log_current("LLM done", format!("turn={turn_id} step={step}"));
            }
            if let Some(reason) = interrupted {
                push!(match reason {
                    Interrupt::Cancel => TurnEvent::TurnCancelled {
                        reason: "cancelled".into(),
                    },
                    Interrupt::Timeout => TurnEvent::TurnFailed {
                        code: "timeout".into(),
                        message: "turn deadline expired during the model call".into(),
                    },
                });
                return events;
            }
            if is_cancelled(&cancel) {
                push!(TurnEvent::TurnCancelled {
                    reason: "cancelled".into(),
                });
                return events;
            }
            let response = match call_result.expect("a result or an interrupt") {
                Ok(response) => response,
                Err(error) => {
                    let (code, message) = llm_failure(error);
                    push!(TurnEvent::TurnFailed { code, message });
                    return events;
                }
            };
            // A stream that closes without a finish reason is incomplete, not
            // a successful empty answer. Fail once and keep partial text out
            // of the transcript.
            if response.finish_reason.is_none() && response.tool_calls.is_empty() {
                push!(TurnEvent::TurnFailed {
                    code: "upstream_error".into(),
                    message: "upstream stream closed before completion".into(),
                });
                return events;
            }
            if visible_text.len() == before_text_len && !response.text.is_empty() {
                let delta = response.text.clone();
                push!(TurnEvent::TextDelta {
                    delta: delta.clone(),
                });
                visible_text.push_str(&delta);
            }
            if response.tool_calls.is_empty() {
                let usage = response.usage;
                if let Err(error) = self.history.append_message(
                    session_id,
                    "assistant",
                    &response.text,
                    None,
                    None,
                ) {
                    push!(TurnEvent::TurnFailed {
                        code: "persistence".into(),
                        message: error.to_string(),
                    });
                    return events;
                }
                if let (Some(context), Some(key)) = (&self.context, &context_key) {
                    if let Err(error) = context
                        .push_message(key, "assistant", &response.text, None, None)
                        .await
                    {
                        push!(TurnEvent::TurnFailed {
                            code: failure_code(&error).into(),
                            message: error.to_string(),
                        });
                        return events;
                    }
                }
                push!(TurnEvent::TurnCompleted {
                    text: visible_text.clone(),
                    finish_reason: finish_reason(response.finish_reason.as_deref()),
                    steps: step,
                    usage: Some(usage),
                });
                return events;
            }

            let public_calls: Vec<&ProviderToolCall> = response
                .tool_calls
                .iter()
                .filter(|call| call.name != "frame")
                .collect();
            let frame_calls: Vec<&ProviderToolCall> = response
                .tool_calls
                .iter()
                .filter(|call| call.name == "frame")
                .collect();

            if total_tool_calls + public_calls.len() > self.max_tool_calls {
                push!(TurnEvent::TurnFailed {
                    code: "max_tool_calls".into(),
                    message: format!(
                        "turn would use {} tool calls (limit {})",
                        total_tool_calls + public_calls.len(),
                        self.max_tool_calls
                    ),
                });
                return events;
            }

            if let Err(error) = self.history.append_message(
                session_id,
                "assistant",
                &response.text,
                None,
                None,
            ) {
                push!(TurnEvent::TurnFailed {
                    code: "persistence".into(),
                    message: error.to_string(),
                });
                return events;
            }
            if let (Some(context), Some(key)) = (&self.context, &context_key) {
                if let Err(error) = context
                    .push_message(key, "assistant", &response.text, None, None)
                    .await
                {
                    push!(TurnEvent::TurnFailed {
                        code: failure_code(&error).into(),
                        message: error.to_string(),
                    });
                    return events;
                }
            } else if public_calls.is_empty() {
                messages.push(Message::assistant(response.text.clone()));
            } else {
                let public_owned: Vec<ProviderToolCall> = public_calls
                    .iter()
                    .map(|call| (*call).clone())
                    .collect();
                messages.push(Message::assistant_calls(
                    response.text.clone(),
                    public_owned,
                ));
            }

            // The hidden frame control is validated and applied once per model
            // step. It creates no public tool event and no tool message.
            if let Some(frames) = &self.frames {
                for call in frame_calls.iter().rev() {
                    match frames.apply_update(session_id, &call.arguments) {
                        Ok(()) => break,
                        Err(error) if matches!(error, TalkError::Persistence(_)) => {
                            push!(TurnEvent::TurnFailed {
                                code: "persistence".into(),
                                message: error.to_string(),
                            });
                            return events;
                        }
                        Err(_) => {
                            // Rejected updates keep prior state and never fail
                            // a valid reply. The service records a diagnostic.
                        }
                    }
                }
            }
            if public_calls.is_empty() {
                continue;
            }

            for call in public_calls.iter().copied() {
                if is_cancelled(&cancel) {
                    push!(TurnEvent::TurnCancelled {
                        reason: "cancelled".into(),
                    });
                    return events;
                }
                if Instant::now() >= deadline {
                    push!(TurnEvent::TurnFailed {
                        code: "timeout".into(),
                        message: "turn deadline expired before a tool call".into(),
                    });
                    return events;
                }

                timing::log_current(
                    "tool call",
                    format!(
                        "turn={turn_id} step={step} name={} args={}",
                        call.name,
                        timing::single_line(&call.arguments)
                    ),
                );
                push!(TurnEvent::ToolStarted {
                    call_id: call.id.clone(),
                    name: call.name.clone(),
                    command: tool_command_summary(&call.name, &call.arguments),
                });
                let tool_task = self.tasks.as_ref().and_then(|tasks| {
                    let kind = match call.name.as_str() {
                        "request" => TaskKind::Request,
                        "bash" => TaskKind::Shell,
                        _ => TaskKind::Turn,
                    };
                    let name = format!("{} {}", call.name, call.id);
                    let id = tasks
                        .create_full(
                            kind,
                            name,
                            Some(session_id),
                            turn_task,
                            None,
                            None,
                            false,
                        )
                        .ok()?;
                    let _ = tasks.start(&id);
                    Some(id)
                });
                let tools = self.tools.clone();
                let tool_name = call.name.clone();
                let tool_arguments = call.arguments.clone();
                let mut join = tokio::task::spawn_blocking(move || {
                    tools.execute(&tool_name, &tool_arguments, Some(deadline))
                });
                let mut tool_interrupted = None;
                let tool_outcome = tokio::select! {
                    biased;
                    outcome = &mut join => Some(outcome),
                    reason = wait_interrupt(cancel.clone(), deadline) => {
                        tool_interrupted = Some(reason);
                        None
                    }
                };
                if let Some(reason) = tool_interrupted {
                    if let (Some(tasks), Some(id)) = (&self.tasks, &tool_task) {
                        let message = match reason {
                            Interrupt::Cancel => "cancelled",
                            Interrupt::Timeout => "timeout",
                        };
                        let _ = tasks.cancel_with_reason(id, Some(message));
                    }
                    push!(match reason {
                        Interrupt::Cancel => TurnEvent::TurnCancelled {
                            reason: "cancelled".into(),
                        },
                        Interrupt::Timeout => TurnEvent::TurnFailed {
                            code: "timeout".into(),
                            message: "turn deadline expired during a tool call".into(),
                        },
                    });
                    return events;
                }
                let mut result = match tool_outcome.expect("a result or an interrupt") {
                    Ok(result) => result,
                    Err(error) => ToolResult::failure(format!("tool task failed: {error}")),
                };
                self.clip_result(&mut result);
                let result_text = if result.ok {
                    &result.stdout
                } else {
                    &result.error
                };
                timing::log_current(
                    "tool result",
                    format!(
                        "turn={turn_id} step={step} name={} ok={} result={}",
                        call.name,
                        result.ok,
                        timing::excerpt(result_text, TOOL_LOG_EXCERPT_CHARS)
                    ),
                );
                if let (Some(tasks), Some(id)) = (&self.tasks, &tool_task) {
                    if result.ok {
                        let _ = tasks.complete(id, &result.stdout);
                    } else {
                        let _ = tasks.fail(id, "tool_failed", &result.error);
                    }
                }
                push!(TurnEvent::ToolFinished {
                    call_id: call.id.clone(),
                    ok: result.ok,
                    output: result.ok.then(|| result.stdout.clone()),
                    error: (!result.ok).then(|| result.error.clone()),
                });

                let content = if call.name == "data" {
                    if result.ok {
                        result.stdout.clone()
                    } else {
                        result.error.clone()
                    }
                } else {
                    result.model_content()
                };
                if let Err(error) = self.history.append_message(
                    session_id,
                    "tool",
                    &content,
                    Some(&call.id),
                    Some(&call.name),
                ) {
                    push!(TurnEvent::TurnFailed {
                        code: "persistence".into(),
                        message: error.to_string(),
                    });
                    return events;
                }
                if let (Some(context), Some(key)) = (&self.context, &context_key) {
                    if let Err(error) = context
                        .push_message(
                            key,
                            "tool",
                            &content,
                            Some(&call.id),
                            Some(&call.name),
                        )
                        .await
                    {
                        push!(TurnEvent::TurnFailed {
                            code: failure_code(&error).into(),
                            message: error.to_string(),
                        });
                        return events;
                    }
                } else {
                    messages.push(Message::tool(
                        call.id.clone(),
                        call.name.clone(),
                        content,
                    ));
                }
                total_tool_calls += 1;
            }
        }

        if is_cancelled(&cancel) {
            push!(TurnEvent::TurnCancelled {
                reason: "cancelled".into(),
            });
            return events;
        }
        push!(TurnEvent::TurnFailed {
            code: "max_steps".into(),
            message: format!("turn hit the {}-step limit", self.max_steps),
        });
        events
    }

    fn clip_result(&self, result: &mut ToolResult) {
        let limit = self.max_tool_result_chars;
        if result.ok {
            result.stdout = clip_output(&result.stdout, limit);
        } else {
            result.error = clip_output(&result.error, limit);
        }
    }
}

fn clip_output(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    const MARKER: &str = "\n[output truncated]";
    let keep = limit.saturating_sub(MARKER.chars().count());
    let mut clipped: String = text.chars().take(keep).collect();
    clipped.push_str(MARKER);
    clipped
}

#[async_trait]
impl AgentManage for AgentService {
    async fn run_turn(&self, session_id: &str, message: &str) -> Vec<TurnEvent> {
        let input = AgentTurnInput::message(message);
        self.run_inner(session_id, None, &input, None, &mut |_| {})
            .await
    }

    async fn run_turn_with_cancel(
        &self,
        session_id: &str,
        message: &str,
        cancel: Arc<AtomicBool>,
    ) -> Vec<TurnEvent> {
        let input = AgentTurnInput::message(message);
        self.run_inner(session_id, None, &input, Some(cancel), &mut |_| {})
            .await
    }

    async fn run_turn_with_events(
        &self,
        session_id: &str,
        turn_id: &str,
        message: &str,
        cancel: Arc<AtomicBool>,
        emit: TurnEventFn,
    ) -> Vec<TurnEvent> {
        let input = AgentTurnInput::message(message);
        let mut callback = |event| emit(event);
        self.run_inner(
            session_id,
            Some(turn_id.to_string()),
            &input,
            Some(cancel),
            &mut callback,
        )
        .await
    }

    async fn run_turn_with_input(
        &self,
        session_id: &str,
        turn_id: &str,
        input: AgentTurnInput,
        cancel: Arc<AtomicBool>,
        emit: TurnEventFn,
    ) -> Vec<TurnEvent> {
        let mut callback = |event| emit(event);
        self.run_inner(
            session_id,
            Some(turn_id.to_string()),
            &input,
            Some(cancel),
            &mut callback,
        )
        .await
    }
}

struct EventSink<'a> {
    events: &'a mut Vec<TurnEvent>,
    emit: &'a mut (dyn FnMut(TurnEvent) + Send),
    visible_text: &'a mut String,
}

impl DeltaSink for EventSink<'_> {
    fn delta(&mut self, delta: &str) {
        let event = TurnEvent::TextDelta {
            delta: delta.to_string(),
        };
        (self.emit)(event.clone());
        self.events.push(event);
        self.visible_text.push_str(delta);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interrupt {
    Cancel,
    Timeout,
}

fn is_cancelled(cancel: &Option<Arc<AtomicBool>>) -> bool {
    cancel
        .as_ref()
        .is_some_and(|token| token.load(Ordering::SeqCst))
}

async fn wait_interrupt(cancel: Option<Arc<AtomicBool>>, deadline: Instant) -> Interrupt {
    loop {
        if is_cancelled(&cancel) {
            return Interrupt::Cancel;
        }
        let now = Instant::now();
        if now >= deadline {
            return Interrupt::Timeout;
        }
        tokio::time::sleep((deadline - now).min(Duration::from_millis(25))).await;
    }
}

fn failure_code(error: &TalkError) -> &'static str {
    match error {
        TalkError::NotFound(_) => "not_found",
        TalkError::ContextTooLarge(_) => "context_too_large",
        _ => "turn_failed",
    }
}

fn llm_failure(error: LlmError) -> (String, String) {
    let code = match &error {
        LlmError::Timeout(_) => "upstream_timeout",
        LlmError::ProviderNotConfigured(_)
        | LlmError::NetworkForbidden(_) => "upstream_unavailable",
        LlmError::Transport(message)
            if message.contains("malformed SSE")
                || message.contains("neither text nor tool calls") =>
        {
            "upstream_error"
        }
        LlmError::Transport(_) => "upstream_unavailable",
        _ => "upstream_error",
    };
    (code.into(), error.to_string())
}

fn finish_reason(reason: Option<&str>) -> String {
    match reason {
        Some("length") => "length".into(),
        Some("content_filter") => "content_filter".into(),
        _ => "stop".into(),
    }
}

