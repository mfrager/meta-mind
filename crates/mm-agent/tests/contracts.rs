//! The loop contract suite: every implementation must pass these shapes.
//!
//! Today the suite runs against [`MockLoop`]. Phase 2 plugs the yoagent
//! adapter into the same suite.

use mm_agent::{
    mock_services, AgentEventKind, AgentLoop, AgentLoopId, AgentMessage, AgentRunRequest,
    AgentRunServices, ContextRefreshPolicy, EnvAttachment, EnvRetention, MockLoop, MockPolicy,
    MockScript, ModelHandle, RequiredCapabilities, ResolvedToolSet, RunId, RunLimits,
    TerminationReason,
};
use mm_core::SessionId;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn request(run_id: &str) -> AgentRunRequest {
    AgentRunRequest {
        run_id: RunId::new(run_id),
        session_id: SessionId::new("session-1"),
        turn_id: None,
        messages: vec![AgentMessage::user("list the workspace")],
        model: ModelHandle::Profile("default".into()),
        system_prompt: "be helpful".into(),
        prompt_ref: None,
        limits: RunLimits::default(),
        tools: ResolvedToolSet::empty(),
        env: EnvAttachment {
            backend: "mock".into(),
            handle_id: None,
            retention: EnvRetention::Ephemeral,
        },
        context_refresh: ContextRefreshPolicy::BeforeEachModelRequest,
        metadata: serde_json::Value::Null,
    }
}

async fn drain(
    mut receiver: tokio::sync::mpsc::Receiver<mm_agent::AgentEvent>,
) -> Vec<mm_agent::AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    events
}

#[tokio::test]
async fn normal_completion_emits_a_monotonic_correlated_trace() {
    let mock_loop = MockLoop::script(MockScript::three_iterations());
    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = mock_loop
        .run(
            request("run-1"),
            mock_services(vec![]),
            sink,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    drop(mock_loop);
    assert_eq!(result.termination, TerminationReason::Completed);
    assert_eq!(result.tool_summary.total, 2);
    assert_eq!(result.tool_summary.succeeded, 2);

    let events = drain(receiver).await;
    assert!(!events.is_empty());
    // Monotonic sequence starting at 0.
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.seq, index as u64);
    }
    // Lifecycle brackets the trace.
    assert_eq!(events.first().unwrap().kind, AgentEventKind::RunStarted);
    assert_eq!(events.last().unwrap().kind, AgentEventKind::RunFinished);
    assert!(events.iter().any(|e| e.kind == AgentEventKind::Terminated));
    // Tool events correlate to their model request.
    let requested: Vec<_> = events
        .iter()
        .filter(|e| e.kind == AgentEventKind::ToolCallRequested)
        .collect();
    assert_eq!(requested.len(), 2);
    for event in requested {
        assert!(matches!(
            event.tool_call_id.as_deref(),
            Some("c1") | Some("c2")
        ));
        assert!(event.model_request_id.is_some());
    }
    // Usage accumulated across iterations.
    assert!(result.usage.tokens_in >= 22);
}

#[tokio::test]
async fn cancellation_mid_run_yields_cancelled() {
    let mock_loop = MockLoop::script(MockScript::three_iterations());
    let cancel = CancellationToken::new();
    cancel.cancel();
    let (sink, _receiver) = mm_agent::AgentEventSink::for_test();
    let error = mock_loop
        .run(request("run-cancel"), mock_services(vec![]), sink, cancel)
        .await
        .unwrap_err();
    assert_eq!(error, mm_agent::AgentLoopError::Cancelled);
}

#[tokio::test]
async fn denied_tools_are_structured_denials_not_failures() {
    let mock_loop = MockLoop::script(MockScript::three_iterations());
    let services = AgentRunServices {
        policy: Arc::new(MockPolicy::deny(vec!["bash".into()])),
        ..mock_services(vec![])
    };
    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = mock_loop
        .run(
            request("run-deny"),
            services,
            sink,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(result.tool_summary.denied, 2);
    assert_eq!(result.tool_summary.succeeded, 0);
    let events = drain(receiver).await;
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == AgentEventKind::ToolCallDenied)
            .count(),
        2
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == AgentEventKind::ToolCallFailed)
            .count(),
        0
    );
}

#[tokio::test]
async fn iteration_budget_terminates_with_max_iterations() {
    let mock_loop = MockLoop::script(MockScript::three_iterations());
    let mut req = request("run-budget");
    req.limits.max_iterations = 1;
    let (sink, _receiver) = mm_agent::AgentEventSink::for_test();
    let result = mock_loop
        .run(req, mock_services(vec![]), sink, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(result.termination, TerminationReason::MaxIterations);
}

#[test]
fn registry_validation_is_explicit() {
    let mut registry = mm_agent::AgentLoopRegistry::new();
    registry.register(Arc::new(MockLoop::script(MockScript::done())));
    // Unknown id.
    let error = registry
        .resolve(&AgentLoopId::new("ghost"), &RequiredCapabilities::default())
        .unwrap_err();
    assert!(error.to_string().contains("ghost"));
    // MockLoop is sequential: parallel_tools must be refused, not degraded.
    let error = registry
        .resolve(
            &AgentLoopId::new("mock"),
            &RequiredCapabilities {
                parallel_tools: true,
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("parallel_tools"));
}
