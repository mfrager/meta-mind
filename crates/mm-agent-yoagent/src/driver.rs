//! [`YoagentLoop`]: the Agentstream-backed yoagent [`AgentLoop`].
//!
//! The driver composes, per run and in this order: the Agentstream provider
//! (plus context hook) → Meta-Mind tools → Meta-Mind policy middleware → the
//! stateless `agent_loop()` → normalized events and result. Neither the loop
//! nor the environment is constructed here beyond this run's wiring; the
//! coordinator (Phase 4) owns resolution and lifetimes.
//!
//! Disabled by construction (see `lib.rs` for the full list): yoagent's
//! stateful `Agent`, session/history, LLM compaction, built-in providers,
//! provider-side retry, parallel tool execution, steering, sub-agents,
//! extensions, input filters, and structured-output schemas.

use std::sync::Arc;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio_util::sync::CancellationToken;

use mm_agent::{
    AgentEventKind as MmKind, AgentEventSink, AgentLoop, AgentLoopCapabilities, AgentLoopError,
    AgentRunRequest, AgentRunResult, AgentRunServices, RequiredCapabilities, TerminationReason,
    ToolCallSummary,
};
use mm_agentstream::LlmGateway;
use yoagent::agent_loop::{agent_loop, AgentLoopConfig};
use yoagent::context::ExecutionLimits;
use yoagent::provider::traits::StreamProvider;
use yoagent::provider::turn_hook::TurnHookProvider;
use yoagent::retry::RetryConfig;
use yoagent::types::{
    AgentContext as YContext, AgentEvent as YEvent, StopReason as YStopReason,
    ToolExecutionStrategy,
};

use crate::context_hook::MetaTurnHook;
use crate::convert::mm_agent_message_to_yo;
use crate::events::{terminal_reason, DrainState};
use crate::provider::AgentstreamProvider;
use crate::tools::{MetaMiddleware, MetaTool, PolicyOutcome};

/// The yoagent [`AgentLoop`] implementation. Every model call flows through
/// the [`LlmGateway`]; the type system enforces it — there is no constructor
/// that accepts anything else.
#[derive(Debug)]
pub struct YoagentLoop {
    gateway: Arc<LlmGateway>,
}

impl YoagentLoop {
    /// Build the loop over an Agentstream gateway. The run's model travels
    /// with the request; there is no loop-level default to drift.
    /// Raw provider clients cannot be passed here: the parameter type is
    /// `Arc<LlmGateway>`, so a bypass does not compile.
    pub fn new(gateway: Arc<LlmGateway>) -> Self {
        Self { gateway }
    }

    /// The model gateway this loop uses. Always Agentstream.
    pub fn model_gateway() -> &'static str {
        "agentstream"
    }

    fn capabilities_for(tools_parallel: bool) -> AgentLoopCapabilities {
        AgentLoopCapabilities {
            streaming: true,
            tool_middleware: true,
            parallel_tools: tools_parallel,
            steering: false,
            resumable: false,
            sub_agents: false,
            context_refresh: true,
            max_model_requests: None,
        }
    }
}

#[async_trait::async_trait]
impl AgentLoop for YoagentLoop {
    fn id(&self) -> mm_agent::AgentLoopId {
        mm_agent::AgentLoopId::new("yoagent")
    }

    fn capabilities(&self) -> AgentLoopCapabilities {
        // v1 runs every tool sequentially; parallel execution stays off until
        // the coordinator can prove a batch `ParallelSafe` (Phase 7).
        Self::capabilities_for(false)
    }

    async fn run(
        &self,
        request: AgentRunRequest,
        services: AgentRunServices,
        events: mm_agent::AgentEventSink,
        cancel: CancellationToken,
    ) -> Result<AgentRunResult, AgentLoopError> {
        self.run_inner(request, services, events, cancel).await
    }
}

impl YoagentLoop {
    async fn run_inner(
        &self,
        request: AgentRunRequest,
        services: AgentRunServices,
        events: mm_agent::AgentEventSink,
        cancel: CancellationToken,
    ) -> Result<AgentRunResult, AgentLoopError> {
        if cancel.is_cancelled() {
            return Err(AgentLoopError::Cancelled);
        }
        // The run's model travels with the request; the loop has no other
        // model source (no ModelConfig, no registry, no default profile).
        let model_name = match &request.model {
            mm_agent::ModelHandle::Profile(name)
            | mm_agent::ModelHandle::AgentstreamHandle(name) => name.clone(),
        };

        // Provider stack: Agentstream at the core, context hook around it.
        // No ModelConfig, no provider registry, no credentials — ever.
        let mut provider =
            AgentstreamProvider::new(Arc::clone(&self.gateway), request.model.clone()).with_run(
                request.session_id.as_str().to_owned(),
                request.run_id.as_str().to_owned(),
            );
        if let Some(turn_id) = &request.turn_id {
            provider = provider.with_turn(turn_id.as_str().to_owned());
        }
        let provider = Arc::new(provider);
        let hook = Arc::new(MetaTurnHook::new(
            Arc::clone(&services.context),
            request.run_id.clone(),
        ));
        let provider: Arc<dyn StreamProvider> =
            Arc::new(TurnHookProvider::new(provider, vec![hook]));

        // Policy outcomes flow to the drain task for ordered Authorized/Denied
        // events; the loop's own Start/End events arrive on its channel.
        let (policy_tx, policy_rx) = unbounded_channel::<PolicyOutcome>();

        // Run-scoped tools: only this run's tools, sequential in v1.
        let tools: Vec<Box<dyn yoagent::AgentTool>> = request
            .tools
            .tools
            .iter()
            .map(|tool| {
                Box::new(MetaTool::new(
                    tool,
                    request.run_id.clone(),
                    Arc::clone(&services.tools),
                )) as Box<dyn yoagent::AgentTool>
            })
            .collect();

        let mut context = YContext {
            system_prompt: request.system_prompt.clone(),
            messages: Vec::new(),
            tools,
        };
        let prompts: Vec<yoagent::AgentMessage> = request
            .messages
            .iter()
            .map(|message| mm_agent_message_to_yo(message, &model_name))
            .collect();

        let mut config = AgentLoopConfig::new(provider, model_name.clone());
        config.max_tokens = Some(request.limits.max_tokens_out);
        config.execution_limits = Some(
            ExecutionLimits::default()
                .with_max_turns(request.limits.max_iterations as usize)
                .with_max_total_tokens(
                    (request.limits.max_tokens_in + request.limits.max_tokens_out) as usize,
                )
                .with_max_duration(std::time::Duration::from_secs(
                    request.limits.wall_clock_secs,
                ))
                .with_max_consecutive_identical_tool_calls(Some(3)),
        );
        config.tool_execution = ToolExecutionStrategy::Sequential;
        config.tool_middleware = vec![Arc::new(MetaMiddleware::new(
            Arc::clone(&services.policy),
            policy_tx,
        ))];
        config.retry_config = RetryConfig::none();
        config.run_label = Some(request.run_id.as_str().to_owned());

        // Drain yoagent events + policy outcomes with one monotonic seq.
        let (tx, rx) = unbounded_channel::<YEvent>();
        let mut drain = DrainState::new(
            request.run_id.clone(),
            request.session_id.clone(),
            request.turn_id.clone(),
        );
        let drain_events = events.clone();
        let drain_handle = tokio::spawn(async move {
            drain_loop(rx, policy_rx, &mut drain, &drain_events)
                .await
                .map(|()| drain)
        });

        let returned = agent_loop(prompts, &mut context, &config, tx, cancel.clone()).await;
        // Release the middleware's policy sender so the drain task sees the
        // policy channel close. The config (and its provider) is done: the
        // transcript lives in `context`, which is kept for the mapping below.
        drop(config);
        let mut drain = drain_handle
            .await
            .map_err(|error| AgentLoopError::Internal(format!("event drain failed: {error}")))?
            .map_err(|error: AgentLoopError| error)?;

        // Terminal mapping mirrors the loop's own outcome classification.
        if cancel.is_cancelled() && terminal_is_cancel(&context.messages) {
            let mut event = terminal_event(&mut drain, MmKind::Cancelled);
            event.detail = serde_json::json!({"reason": "cancelled"});
            events.emit(event).await?;
            return Err(AgentLoopError::Cancelled);
        }
        let reason = terminal_reason(
            &context.messages,
            cancel.is_cancelled(),
            drain.loop_aborted,
            drain.loop_abort_reason.as_deref(),
            drain.input_rejected.as_deref(),
        );
        if reason == TerminationReason::Cancelled {
            let mut event = terminal_event(&mut drain, MmKind::Cancelled);
            event.detail = serde_json::json!({"reason": "cancelled"});
            events.emit(event).await?;
            return Err(AgentLoopError::Cancelled);
        }

        let usage = mm_llm::Usage {
            tokens_in: u32::try_from(drain.usage_in.max(drain.agent_end_stats_in))
                .unwrap_or(u32::MAX),
            tokens_out: u32::try_from(drain.usage_out.max(drain.agent_end_stats_out))
                .unwrap_or(u32::MAX),
            cost_micros: 0,
            latency_ms: 0,
        };
        let tool_summary = ToolCallSummary {
            total: drain.tool_total,
            succeeded: drain.tool_succeeded,
            failed: drain.tool_failed,
            denied: drain.tool_denied,
        };
        // Budget terminations get their own event before the terminal one,
        // so the trace shows what fired, not just how the run ended.
        if matches!(
            reason,
            TerminationReason::MaxIterations
                | TerminationReason::TokenBudgetExhausted
                | TerminationReason::TimeBudgetExhausted
        ) {
            let mut budget = terminal_event(&mut drain, MmKind::BudgetExhausted);
            budget.detail = serde_json::json!({"reason": reason.to_string()});
            events.emit(budget).await?;
        }
        let mut terminated = terminal_event(&mut drain, MmKind::Terminated);
        terminated.detail = serde_json::json!({
            "reason": reason.to_string(),
            "new_messages": returned.len(),
        });
        events.emit(terminated).await?;
        let finished = terminal_event(&mut drain, MmKind::RunFinished);
        events.emit(finished).await?;

        Ok(AgentRunResult {
            messages: DrainState::transcript_to_mm(&context.messages),
            termination: reason,
            usage,
            tool_summary,
            artifacts: Vec::new(),
        })
    }
}

/// A cancel counts only when the loop recorded it (stop marker or aborted
/// turn). A cancel that arrives after a finished model stop changes nothing.
fn terminal_is_cancel(transcript: &[yoagent::AgentMessage]) -> bool {
    use yoagent::agent_loop::CANCELLED_MARKER as CANCELLED;
    use yoagent::types::{Content as YContent, Message as YMessage};
    if let Some(yoagent::AgentMessage::Llm(YMessage::User { content, .. })) = transcript.last() {
        if matches!(content.first(), Some(YContent::Text { text }) if text == CANCELLED) {
            return true;
        }
    }
    if let Some(yoagent::AgentMessage::Llm(YMessage::Assistant { stop_reason, .. })) =
        transcript.last()
    {
        if *stop_reason == YStopReason::Aborted {
            return true;
        }
    }
    false
}

fn terminal_event(drain: &mut DrainState, kind: MmKind) -> mm_agent::AgentEvent {
    // Sequence through a fresh state tick: reuse the drain's counter via a
    // policy-free path by emitting through a throwaway outcome is overkill;
    // instead advance here with direct construction.
    drain.advance(kind)
}

/// Drain both channels until the loop closes its sender and policy verdicts
/// stop arriving.
async fn drain_loop(
    mut rx: UnboundedReceiver<YEvent>,
    mut policy_rx: UnboundedReceiver<PolicyOutcome>,
    drain: &mut DrainState,
    sink: &AgentEventSink,
) -> Result<(), AgentLoopError> {
    let mut yo_closed = false;
    let mut policy_closed = false;
    while !(yo_closed && policy_closed) {
        tokio::select! {
            event = rx.recv(), if !yo_closed => {
                match event {
                    Some(event) => {
                        if drain.ingest(event, sink).await? {
                            yo_closed = true;
                        }
                    }
                    None => yo_closed = true,
                }
            }
            outcome = policy_rx.recv(), if !policy_closed => {
                match outcome {
                    Some(outcome) => drain.ingest_policy(outcome, sink).await?,
                    None => policy_closed = true,
                }
            }
        }
    }
    Ok(())
}

/// Check that `required` is satisfiable by this implementation. The
/// coordinator calls this before resolving `yoagent`: unsupported
/// configuration fails here instead of silently degrading.
pub fn check_capabilities(required: &RequiredCapabilities) -> Result<(), AgentLoopError> {
    let caps = YoagentLoop::capabilities_for(false);
    let missing = caps.missing(required);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(AgentLoopError::Unsupported(format!(
            "agent loop `yoagent` is missing required capabilities: [{}]",
            missing.join(", ")
        )))
    }
}
