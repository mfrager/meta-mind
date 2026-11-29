//! The Agentstream-backed [`StreamProvider`].
//!
//! [`AgentstreamProvider`] is the only component permitted to turn a
//! Meta-Mind model request into an Agentstream request. It holds an
//! [`LlmGateway`] — never a provider registry, `ModelConfig`, raw HTTP
//! client, or credential. There is deliberately no constructor that accepts
//! anything else, so bypassing Agentstream does not compile.
//!
//! Retry policy has one owner: Agentstream. The loop runs with yoagent
//! retries disabled (`RetryConfig::none`), so every attempt the gateway
//! makes is journaled exactly once and partial output from a failed attempt
//! is never presented as the final response.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use mm_agent::ModelHandle as MmModelHandle;
use mm_agentstream::LlmGateway;
use mm_llm::{scope, CallContext, LlmClient as _};
use yoagent::provider::traits::{
    ProviderError as YProviderError, StreamConfig, StreamEvent, StreamProvider,
};
use yoagent::types::Message as YMessage;

use crate::convert::{llm_response_to_yo, provider_error_for_llm, stream_config_to_llm_request};

/// Forwards Agentstream stream deltas into yoagent [`StreamEvent`]s.
struct ForwardSink {
    tx: UnboundedSender<StreamEvent>,
}

impl ForwardSink {
    fn send(&self, event: StreamEvent) {
        // The loop may have gone away (cancelled run); drops are fine.
        let _ = self.tx.send(event);
    }
}

impl mm_llm::DeltaSink for ForwardSink {
    fn delta(&mut self, delta: &str) {
        if !delta.is_empty() {
            self.send(StreamEvent::TextDelta {
                content_index: 0,
                delta: delta.to_owned(),
            });
        }
    }

    fn reasoning_delta(&mut self, delta: &str) {
        if !delta.is_empty() {
            self.send(StreamEvent::ThinkingDelta {
                content_index: 0,
                delta: delta.to_owned(),
            });
        }
    }
}

/// A [`StreamProvider`] that streams every model call through Agentstream.
///
/// Constructed per run (it carries the run's journal attribution). The
/// gateway is shared; the call sequence is per provider instance.
#[derive(Debug)]
pub struct AgentstreamProvider {
    gateway: Arc<LlmGateway>,
    model: MmModelHandle,
    session_id: Option<String>,
    run_id: Option<String>,
    turn_id: Option<String>,
    seq: AtomicU64,
}

impl AgentstreamProvider {
    /// Build a provider over `gateway`. This is the only constructor: the
    /// gateway is always Agentstream-backed, so model calls cannot bypass
    /// the journal.
    pub fn new(gateway: Arc<LlmGateway>, model: MmModelHandle) -> Self {
        Self {
            gateway,
            model,
            session_id: None,
            run_id: None,
            turn_id: None,
            seq: AtomicU64::new(0),
        }
    }

    /// Attribute journal entries to this session/run. The driver sets this
    /// per run so Agentstream request ids correlate with the run trace.
    pub fn with_run(mut self, session_id: impl Into<String>, run_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self.run_id = Some(run_id.into());
        self
    }

    /// Attribute journal entries to the turn that started the run, so
    /// `llm.*` events carry the same `turn_id` as the matching `run.*` events.
    pub fn with_turn(mut self, turn_id: impl Into<String>) -> Self {
        self.turn_id = Some(turn_id.into());
        self
    }

    /// The model name sent on the wire.
    fn model_name(&self) -> String {
        match &self.model {
            MmModelHandle::Profile(name) | MmModelHandle::AgentstreamHandle(name) => name.clone(),
        }
    }
}

impl StreamProvider for AgentstreamProvider {
    fn stream<'life0, 'async_trait>(
        &'life0 self,
        config: StreamConfig,
        tx: UnboundedSender<StreamEvent>,
        cancel: CancellationToken,
    ) -> std::pin::Pin<
        Box<dyn futures::Future<Output = Result<YMessage, YProviderError>> + Send + 'async_trait>,
    >
    where
        Self: 'async_trait,
        'life0: 'async_trait,
    {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(YProviderError::Cancelled);
            }
            let request = stream_config_to_llm_request(&config, &self.model);
            let seq = self.seq.fetch_add(1, Ordering::SeqCst);
            let mut context = CallContext::new("agent.yoagent").with_origin("agent.yoagent");
            if let Some(session) = &self.session_id {
                context = context.with_session(session.clone());
            }
            if let Some(run) = &self.run_id {
                context = context.with_run(run.clone());
            }
            if let Some(turn) = &self.turn_id {
                context = context.with_turn(turn.clone());
            }
            context = context.with_pass("agent-loop", Some(u32::try_from(seq).unwrap_or(u32::MAX)));
            let mut sink = ForwardSink { tx: tx.clone() };
            sink.send(StreamEvent::Start);
            // The gateway owns retry and journaling. `select!` keeps
            // cancellation prompt even when the transport stalls: a cancel
            // here ends the turn as Aborted, never as a fabricated answer.
            let response = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(YProviderError::Cancelled),
                result = scope(context, self.gateway.complete_stream(&request, &mut sink)) => {
                    result.map_err(|error| {
                        if cancel.is_cancelled() {
                            YProviderError::Cancelled
                        } else {
                            provider_error_for_llm(&error)
                        }
                    })?
                }
            };
            // Surface the completed tool calls as stream events (the loop
            // also reads them from the returned message; these are for
            // streaming UI parity with native providers).
            for (index, call) in response.tool_calls.iter().enumerate() {
                let content_index = index.saturating_add(1);
                sink.send(StreamEvent::ToolCallStart {
                    content_index,
                    id: call.id.clone(),
                    name: call.name.clone(),
                });
                sink.send(StreamEvent::ToolCallDelta {
                    content_index,
                    delta: call.arguments.clone(),
                });
                sink.send(StreamEvent::ToolCallEnd { content_index });
            }
            // The sender clones held by `sink` must be dropped before
            // returning: the loop decides retry/end-of-turn only after the
            // channel closes.
            drop(sink);
            drop(tx);
            let message = llm_response_to_yo(&response, &self.model_name());
            Ok(message)
        })
    }
}
