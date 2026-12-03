//! Scripted mocks for the loop contract suite.
//!
//! [`MockLoop`] drives a scripted model/tool/termination sequence through the
//! same [`AgentRunServices`] surface real loops use, emitting monotonically
//! sequenced [`crate::events::AgentEvent`]s. Phase 4 reuses these mocks to
//! prove the coordinator is independent of any concrete loop.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

use crate::capabilities::AgentLoopCapabilities;
use crate::errors::AgentLoopError;
use crate::events::{AgentEvent, AgentEventKind, AgentEventSink};
use crate::ids::{AgentLoopId, RunId};
use crate::model::{AgentModelRequest, AgentModelResponse, AgentModelStream, ModelToolCall};
use crate::registry::AgentLoop;
use crate::request::{AgentMessage, AgentRole, AgentRunRequest, ContentBlock};
use crate::result::{AgentRunResult, TerminationReason, ToolCallSummary};
use crate::services::{
    AgentRunServices, ArtifactRef, ArtifactStore, ContextService, ContextUpdate, PolicyDecision,
    PolicyGate, ToolCall, ToolExecutor, ToolResult,
};

/// One scripted run: model responses in order, canned tool results by call
/// id (falling back to `default_tool_result`), and the terminal reason.
#[derive(Debug, Clone)]
pub struct MockScript {
    /// Model responses, one per iteration.
    pub model_responses: Vec<AgentModelResponse>,
    /// Canned tool results by tool-call id.
    pub tool_results: HashMap<String, ToolResult>,
    /// Fallback result when a call id has no canned entry.
    pub default_tool_result: ToolResult,
    /// How the run ends after the script is consumed.
    pub termination: TerminationReason,
}

impl Default for MockScript {
    fn default() -> Self {
        Self {
            model_responses: vec![AgentModelResponse::text("done")],
            tool_results: HashMap::new(),
            default_tool_result: ToolResult {
                tool_call_id: String::new(),
                ok: true,
                payload: serde_json::json!({"ok": true}),
                error: None,
                log: None,
            },
            termination: TerminationReason::Completed,
        }
    }
}

impl MockScript {
    /// A one-shot script that answers with `reply` and completes.
    pub fn done() -> Self {
        Self::default()
    }

    /// A three-iteration script: model -> tool -> model -> done.
    pub fn three_iterations() -> Self {
        Self {
            model_responses: vec![
                AgentModelResponse {
                    text: "checking".into(),
                    reasoning: None,
                    tool_calls: vec![ModelToolCall {
                        id: "c1".into(),
                        name: "bash".into(),
                        arguments: serde_json::json!({"command": "ls"}),
                    }],
                    finish_reason: "tool_calls".into(),
                    tokens_in: 10,
                    tokens_out: 5,
                },
                AgentModelResponse {
                    text: "verifying".into(),
                    reasoning: None,
                    tool_calls: vec![ModelToolCall {
                        id: "c2".into(),
                        name: "bash".into(),
                        arguments: serde_json::json!({"command": "pwd"}),
                    }],
                    finish_reason: "tool_calls".into(),
                    tokens_in: 12,
                    tokens_out: 6,
                },
                AgentModelResponse::text("all done"),
            ],
            tool_results: HashMap::new(),
            default_tool_result: ToolResult {
                tool_call_id: String::new(),
                ok: true,
                payload: serde_json::json!({"stdout": "", "exit_status": 0}),
                error: None,
                log: None,
            },
            termination: TerminationReason::Completed,
        }
    }
}

/// A scripted [`AgentLoop`] used by the contract suite.
#[derive(Debug, Clone)]
pub struct MockLoop {
    id: AgentLoopId,
    caps: AgentLoopCapabilities,
    script: MockScript,
}

impl MockLoop {
    /// A sequential mock loop named `"mock"`.
    pub fn script(script: MockScript) -> Self {
        Self {
            id: AgentLoopId::new("mock"),
            caps: AgentLoopCapabilities::default(),
            script,
        }
    }

    /// Override the advertised capabilities.
    pub fn with_caps(mut self, caps: AgentLoopCapabilities) -> Self {
        self.caps = caps;
        self
    }
}

#[async_trait::async_trait]
impl AgentLoop for MockLoop {
    fn id(&self) -> AgentLoopId {
        self.id.clone()
    }

    fn capabilities(&self) -> AgentLoopCapabilities {
        self.caps.clone()
    }

    async fn run(
        &self,
        request: AgentRunRequest,
        services: AgentRunServices,
        events: AgentEventSink,
        cancel: CancellationToken,
    ) -> Result<AgentRunResult, AgentLoopError> {
        let mut seq = 0_u64;
        let emit = async |seq: &mut u64,
                          iteration: u32,
                          kind: AgentEventKind,
                          detail: serde_json::Value,
                          tool_call_id: Option<String>,
                          model_request_id: Option<String>| {
            let event = AgentEvent {
                run_id: request.run_id.clone(),
                session_id: request.session_id.clone(),
                turn_id: request.turn_id.clone(),
                seq: *seq,
                iteration,
                kind,
                parent_seq: (*seq).checked_sub(1),
                model_request_id,
                tool_call_id,
                detail,
            };
            *seq += 1;
            events.emit(event).await
        };

        emit(
            &mut seq,
            0,
            AgentEventKind::RunStarted,
            serde_json::json!({"loop": self.id.as_str()}),
            None,
            None,
        )
        .await?;

        if cancel.is_cancelled() {
            emit(
                &mut seq,
                0,
                AgentEventKind::Cancelled,
                serde_json::Value::Null,
                None,
                None,
            )
            .await?;
            return Err(AgentLoopError::Cancelled);
        }

        let mut messages: Vec<AgentMessage> = Vec::new();
        let mut usage = mm_llm::Usage::default();
        let mut summary = ToolCallSummary::default();
        let mut iteration = 0_u32;

        for response in &self.script.model_responses {
            if cancel.is_cancelled() {
                emit(
                    &mut seq,
                    iteration,
                    AgentEventKind::Cancelled,
                    serde_json::Value::Null,
                    None,
                    None,
                )
                .await?;
                return Err(AgentLoopError::Cancelled);
            }
            if iteration >= request.limits.max_iterations {
                emit(
                    &mut seq,
                    iteration,
                    AgentEventKind::BudgetExhausted,
                    serde_json::json!({"budget": "max_iterations"}),
                    None,
                    None,
                )
                .await?;
                return Ok(finished(
                    &request,
                    messages,
                    usage,
                    summary,
                    TerminationReason::MaxIterations,
                ));
            }

            let model_request_id = format!("mock-req-{iteration}");
            emit(
                &mut seq,
                iteration,
                AgentEventKind::ModelRequestStarted,
                serde_json::json!({"seq": iteration}),
                None,
                Some(model_request_id.clone()),
            )
            .await?;
            emit(
                &mut seq,
                iteration,
                AgentEventKind::AssistantMessage,
                serde_json::json!({"text": response.text}),
                None,
                Some(model_request_id.clone()),
            )
            .await?;

            usage.tokens_in = usage.tokens_in.saturating_add(response.tokens_in);
            usage.tokens_out = usage.tokens_out.saturating_add(response.tokens_out);
            messages.push(AgentMessage {
                role: AgentRole::Assistant,
                blocks: {
                    let mut blocks = vec![ContentBlock::Text {
                        text: response.text.clone(),
                    }];
                    for call in &response.tool_calls {
                        blocks.push(ContentBlock::ToolCall {
                            id: call.id.clone(),
                            name: call.name.clone(),
                            arguments: call.arguments.clone(),
                        });
                    }
                    blocks
                },
            });

            for call in &response.tool_calls {
                if summary.total >= request.limits.max_tool_calls {
                    emit(
                        &mut seq,
                        iteration,
                        AgentEventKind::BudgetExhausted,
                        serde_json::json!({"budget": "max_tool_calls"}),
                        None,
                        None,
                    )
                    .await?;
                    return Ok(finished(
                        &request,
                        messages,
                        usage,
                        summary,
                        TerminationReason::MaxIterations,
                    ));
                }
                summary.total += 1;
                emit(
                    &mut seq,
                    iteration,
                    AgentEventKind::ToolCallRequested,
                    serde_json::json!({"name": call.name}),
                    Some(call.id.clone()),
                    Some(model_request_id.clone()),
                )
                .await?;

                match services.policy.decide(&call.name, &call.arguments).await? {
                    PolicyDecision::Allow => {
                        emit(
                            &mut seq,
                            iteration,
                            AgentEventKind::ToolCallAuthorized,
                            serde_json::Value::Null,
                            Some(call.id.clone()),
                            Some(model_request_id.clone()),
                        )
                        .await?;
                    }
                    PolicyDecision::Deny { reason } => {
                        summary.denied += 1;
                        emit(
                            &mut seq,
                            iteration,
                            AgentEventKind::ToolCallDenied,
                            serde_json::json!({"reason": reason}),
                            Some(call.id.clone()),
                            Some(model_request_id.clone()),
                        )
                        .await?;
                        continue;
                    }
                    PolicyDecision::RequireApproval { reason } => {
                        summary.denied += 1;
                        emit(
                            &mut seq,
                            iteration,
                            AgentEventKind::ToolCallDenied,
                            serde_json::json!({"reason": reason, "approval": "required"}),
                            Some(call.id.clone()),
                            Some(model_request_id.clone()),
                        )
                        .await?;
                        continue;
                    }
                }

                emit(
                    &mut seq,
                    iteration,
                    AgentEventKind::ToolCallStarted,
                    serde_json::Value::Null,
                    Some(call.id.clone()),
                    Some(model_request_id.clone()),
                )
                .await?;
                let tool_call = ToolCall::new(
                    &request.run_id,
                    call.id.clone(),
                    call.name.clone(),
                    call.arguments.clone(),
                );
                let mut result = services.tools.execute(tool_call, cancel.clone()).await?;
                if result.tool_call_id.is_empty() {
                    result.tool_call_id = call.id.clone();
                }
                if result.ok {
                    summary.succeeded += 1;
                } else {
                    summary.failed += 1;
                }
                emit(
                    &mut seq,
                    iteration,
                    if result.ok {
                        AgentEventKind::ToolCallCompleted
                    } else {
                        AgentEventKind::ToolCallFailed
                    },
                    serde_json::json!({"ok": result.ok}),
                    Some(call.id.clone()),
                    Some(model_request_id.clone()),
                )
                .await?;
                messages.push(AgentMessage {
                    role: AgentRole::Tool,
                    blocks: vec![ContentBlock::ToolResult {
                        tool_call_id: call.id.clone(),
                        name: call.name.clone(),
                        result: result.payload.clone(),
                        is_error: !result.ok,
                    }],
                });
            }

            // Context refresh hook runs between iterations, like the real loops.
            let _update = services
                .context
                .refresh_before_request(&request.run_id)
                .await?;
            emit(
                &mut seq,
                iteration,
                AgentEventKind::LoopContinued,
                serde_json::Value::Null,
                None,
                None,
            )
            .await?;
            iteration += 1;
        }

        let termination = if cancel.is_cancelled() {
            TerminationReason::Cancelled
        } else {
            self.script.termination
        };
        emit(
            &mut seq,
            iteration,
            AgentEventKind::Terminated,
            serde_json::json!({"reason": termination.to_string()}),
            None,
            None,
        )
        .await?;
        emit(
            &mut seq,
            iteration,
            AgentEventKind::RunFinished,
            serde_json::Value::Null,
            None,
            None,
        )
        .await?;
        if termination == TerminationReason::Cancelled {
            return Err(AgentLoopError::Cancelled);
        }
        Ok(finished(&request, messages, usage, summary, termination))
    }
}

fn finished(
    request: &AgentRunRequest,
    messages: Vec<AgentMessage>,
    usage: mm_llm::Usage,
    tool_summary: ToolCallSummary,
    termination: TerminationReason,
) -> AgentRunResult {
    let _ = request;
    AgentRunResult {
        messages,
        termination,
        usage,
        tool_summary,
        artifacts: Vec::new(),
    }
}

/// A scripted [`AgentModelStream`]: replays `responses` in order.
#[derive(Debug)]
pub struct MockModel {
    responses: Mutex<Vec<AgentModelResponse>>,
}

impl MockModel {
    /// Replay these responses in order (repeating the last when exhausted).
    pub fn script(responses: Vec<AgentModelResponse>) -> Self {
        Self {
            responses: Mutex::new(responses),
        }
    }
}

#[async_trait::async_trait]
impl AgentModelStream for MockModel {
    async fn complete(
        &self,
        _request: AgentModelRequest,
        cancel: CancellationToken,
    ) -> Result<AgentModelResponse, AgentLoopError> {
        if cancel.is_cancelled() {
            return Err(AgentLoopError::Cancelled);
        }
        let mut responses = self.responses.lock().unwrap_or_else(|e| e.into_inner());
        if responses.len() > 1 {
            Ok(responses.remove(0))
        } else if let Some(last) = responses.first().cloned() {
            Ok(last)
        } else {
            Ok(AgentModelResponse::text("done"))
        }
    }
}

/// A canned [`ToolExecutor`] that counts effects by idempotency key.
#[derive(Debug)]
pub struct MockToolExecutor {
    results: Mutex<HashMap<String, ToolResult>>,
    default: Mutex<ToolResult>,
    effects: Mutex<HashMap<String, u32>>,
}

impl Default for MockToolExecutor {
    fn default() -> Self {
        Self::ok()
    }
}

impl MockToolExecutor {
    /// Always succeed with an empty payload.
    pub fn ok() -> Self {
        Self {
            results: Mutex::new(HashMap::new()),
            default: Mutex::new(ToolResult {
                tool_call_id: String::new(),
                ok: true,
                payload: serde_json::json!({"ok": true}),
                error: None,
                log: None,
            }),
            effects: Mutex::new(HashMap::new()),
        }
    }

    /// How many times `idempotency_key` was executed.
    pub fn effect_count(&self, idempotency_key: &str) -> u32 {
        self.effects
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(idempotency_key)
            .copied()
            .unwrap_or(0)
    }
}

#[async_trait::async_trait]
impl ToolExecutor for MockToolExecutor {
    async fn execute(
        &self,
        call: ToolCall,
        cancel: CancellationToken,
    ) -> Result<ToolResult, AgentLoopError> {
        if cancel.is_cancelled() {
            return Err(AgentLoopError::Cancelled);
        }
        {
            let mut effects = self.effects.lock().unwrap_or_else(|e| e.into_inner());
            *effects.entry(call.idempotency_key.clone()).or_insert(0) += 1;
        }
        let results = self.results.lock().unwrap_or_else(|e| e.into_inner());
        let mut result = results.get(&call.id).cloned().unwrap_or_else(|| {
            self.default
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        });
        result.tool_call_id = call.id.clone();
        Ok(result)
    }
}

/// An allow-all [`PolicyGate`] with an optional deny list.
#[derive(Debug, Default)]
pub struct MockPolicy {
    denied: Vec<String>,
}

impl MockPolicy {
    /// Allow everything.
    pub fn allow_all() -> Self {
        Self::default()
    }

    /// Deny exactly these tool names.
    pub fn deny(tools: Vec<String>) -> Self {
        Self { denied: tools }
    }
}

#[async_trait::async_trait]
impl PolicyGate for MockPolicy {
    async fn decide(
        &self,
        tool: &str,
        _args: &serde_json::Value,
    ) -> Result<PolicyDecision, AgentLoopError> {
        if self.denied.iter().any(|name| name == tool) {
            Ok(PolicyDecision::Deny {
                reason: format!("mock policy denies `{tool}`"),
            })
        } else {
            Ok(PolicyDecision::Allow)
        }
    }
}

/// A no-op [`ContextService`].
#[derive(Debug, Default)]
pub struct MockContext;

#[async_trait::async_trait]
impl ContextService for MockContext {
    async fn refresh_before_request(
        &self,
        _run_id: &RunId,
    ) -> Result<ContextUpdate, AgentLoopError> {
        Ok(ContextUpdate::default())
    }
}

/// An in-memory [`ArtifactStore`].
#[derive(Debug, Default)]
pub struct MockArtifacts {
    stored: Mutex<HashMap<String, Vec<u8>>>,
    next: Mutex<u64>,
}

#[async_trait::async_trait]
impl ArtifactStore for MockArtifacts {
    async fn put(&self, bytes: Vec<u8>, media_type: &str) -> Result<ArtifactRef, AgentLoopError> {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        *next += 1;
        let id = format!("artifact-{next}");
        let reference = ArtifactRef {
            id: id.clone(),
            media_type: media_type.to_owned(),
            size_bytes: bytes.len() as u64,
        };
        self.stored
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, bytes);
        Ok(reference)
    }

    async fn get(&self, id: &str) -> Result<Option<Vec<u8>>, AgentLoopError> {
        Ok(self
            .stored
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned())
    }
}

/// A ready-made [`AgentRunServices`] built from mocks.
pub fn mock_services(model_responses: Vec<AgentModelResponse>) -> AgentRunServices {
    AgentRunServices {
        model: Arc::new(MockModel::script(model_responses)),
        tools: Arc::new(MockToolExecutor::ok()),
        policy: Arc::new(MockPolicy::allow_all()),
        context: Arc::new(MockContext),
        artifacts: Arc::new(MockArtifacts::default()),
        env_handle_id: None,
    }
}
