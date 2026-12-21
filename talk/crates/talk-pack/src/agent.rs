//! The Talk turn loop: prompt, model stream, tool calls, persistence, events.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use mm_llm::{CacheMode, DeltaSink, LlmError, LlmRequest, Message, Purpose};
use serde_json::Value;
use ulid::Ulid;

use crate::bash::bash_tool_schema;
use crate::error::TalkError;
use crate::runtime::{
    AgentManage, AgentTurnInput, ConversationHistory, LlmComplete, PromptAssemble, ToolsExecute,
    TurnEvent, TurnEventFn,
};
use crate::timing;

pub struct AgentService {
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
            llm,
            tools,
            model,
            max_steps,
            max_tool_calls,
            turn_timeout,
            max_tokens,
            temperature,
            ids: Mutex::new(ulid::Generator::new()),
        }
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

        let mut messages = match &input.history {
            Some(history) => self.prompt.assemble_history(history, message),
            None => match self.prompt.assemble(session_id, message) {
                Ok(messages) => messages,
                Err(error) => {
                    let code = if matches!(error, TalkError::NotFound(_)) {
                        "not_found"
                    } else {
                        "turn_failed"
                    };
                    push!(TurnEvent::TurnFailed {
                        code: code.into(),
                        message: error.to_string(),
                    });
                    return events;
                }
            },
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

            let mut request = LlmRequest::new(Purpose::Converse, messages.clone())
                .with_model(self.model.clone())
                .with_cache(CacheMode::Bypass)
                .with_max_tokens(max_tokens)
                .with_tools(vec![bash_tool_schema()]);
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
                push!(TurnEvent::TurnCompleted {
                    text: visible_text.clone(),
                    finish_reason: finish_reason(response.finish_reason.as_deref()),
                    steps: step,
                    usage: Some(usage),
                });
                return events;
            }

            if total_tool_calls + response.tool_calls.len() > self.max_tool_calls {
                push!(TurnEvent::TurnFailed {
                    code: "max_tool_calls".into(),
                    message: format!(
                        "turn would use {} tool calls (limit {})",
                        total_tool_calls + response.tool_calls.len(),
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
            messages.push(Message::assistant_calls(
                response.text.clone(),
                response.tool_calls.clone(),
            ));

            for call in &response.tool_calls {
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

                push!(TurnEvent::ToolStarted {
                    call_id: call.id.clone(),
                    name: call.name.clone(),
                    command: command_from_arguments(&call.arguments),
                });
                let result =
                    self.tools
                        .execute(&call.name, &call.arguments, Some(deadline));
                push!(TurnEvent::ToolFinished {
                    call_id: call.id.clone(),
                    ok: result.ok,
                    output: result.ok.then(|| result.stdout.clone()),
                    error: (!result.ok).then(|| result.error.clone()),
                });

                let content = result.model_content();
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
                messages.push(Message::tool(call.id.clone(), call.name.clone(), content));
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

fn command_from_arguments(arguments: &str) -> String {
    serde_json::from_str::<Value>(arguments)
        .ok()
        .and_then(|value| value.get("command").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| arguments.to_string())
}
