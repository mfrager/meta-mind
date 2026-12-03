//! The Phase 2 adapter suite: the yoagent loop against a real Agentstream
//! journal (gateway + scripted `MockClient`, no network).
//!
//! Every test proves an architectural invariant, not just behavior:
//! journal-before-dispatch, fail-closed bypass impossibility, Agentstream
//! retry ownership, cancellation, budgets, capability honesty, and the
//! normalized terminal mapping.

use std::sync::Arc;

use mm_agent::{
    AgentEvent, AgentEventKind, AgentLoop, AgentLoopId, AgentMessage, AgentRunRequest,
    ContextRefreshPolicy, EnvAttachment, EnvRetention, ModelHandle, RequiredCapabilities,
    ResolvedTool, ResolvedToolSet, RunId, RunLimits, TerminationReason, mock_services,
};
use mm_agent_yoagent::YoagentLoop;
use mm_agentstream::{EventStore, LlmGateway};
use mm_core::SessionId;
use mm_llm::{MockClient, ProviderToolCall, ScriptedResponse};
use tokio_util::sync::CancellationToken;

const SESSION: &str = "session-1";

fn stack(script: Vec<ScriptedResponse>) -> (tempfile::TempDir, Arc<EventStore>, Arc<LlmGateway>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(EventStore::new(dir.path()).unwrap());
    store.ensure_session(SESSION, "operator", None).unwrap();
    let gateway = Arc::new(LlmGateway::new(
        Arc::new(MockClient::script(script)),
        store.clone(),
    ));
    (dir, store, gateway)
}

fn bash_tools() -> ResolvedToolSet {
    ResolvedToolSet {
        tools: vec![ResolvedTool {
            name: "bash".into(),
            description: "run a shell command".into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"],
            }),
        }],
    }
}

fn request(run_id: &str, text: &str) -> AgentRunRequest {
    AgentRunRequest {
        run_id: RunId::new(run_id),
        session_id: SessionId::new(SESSION),
        turn_id: None,
        messages: vec![AgentMessage::user(text)],
        model: ModelHandle::Profile("test-model".into()),
        system_prompt: "be helpful".into(),
        prompt_ref: None,
        limits: RunLimits::default(),
        tools: bash_tools(),
        env: EnvAttachment {
            backend: "mock".into(),
            handle_id: None,
            retention: EnvRetention::Ephemeral,
        },
        context_refresh: ContextRefreshPolicy::BeforeEachModelRequest,
        metadata: serde_json::Value::Null,
    }
}

async fn drain(mut receiver: tokio::sync::mpsc::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    events
}

fn kinds(events: &[AgentEvent]) -> Vec<AgentEventKind> {
    events.iter().map(|event| event.kind).collect()
}

#[tokio::test]
async fn text_only_run_ends_as_model_stop_with_a_journaled_request() {
    let (_dir, store, gateway) = stack(vec![ScriptedResponse::text("hello there")]);
    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = YoagentLoop::new(gateway)
        .run(
            request("run-text", "hi"),
            mock_services(vec![]),
            sink,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(result.termination, TerminationReason::ModelStop);
    assert!(
        result
            .messages
            .iter()
            .any(|message| message.text_content(false).contains("hello"))
    );

    let events = drain(receiver).await;
    assert!(kinds(&events).contains(&AgentEventKind::RunStarted));
    assert!(kinds(&events).contains(&AgentEventKind::Terminated));

    // Journal correlation: full request then terminal response, attributed.
    let logged = store.events(SESSION, 1, None).unwrap();
    let request_event = logged
        .iter()
        .find(|event| event.event_type.as_str() == "llm.request");
    let request_event = request_event.expect("agentstream must journal the request");
    assert_eq!(request_event.data["messages"].as_array().unwrap().len(), 2);
    assert_eq!(request_event.data["tools"].as_array().unwrap().len(), 1);
    assert_eq!(request_event.data["strategy"], "agent.yoagent");
    assert!(
        logged
            .iter()
            .any(|event| event.event_type.as_str() == "llm.response")
    );
}

#[tokio::test]
async fn mixed_text_and_tool_call_round_trip_through_auth_and_exec() {
    let (_dir, _store, gateway) = stack(vec![
        ScriptedResponse::text("checking").with_tool_calls(vec![ProviderToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: r#"{"command": "ls"}"#.into(),
        }]),
        ScriptedResponse::text("all done"),
    ]);
    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = YoagentLoop::new(gateway)
        .run(
            request("run-tool", "list files"),
            mock_services(vec![]),
            sink,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(result.termination, TerminationReason::ModelStop);
    assert_eq!(result.tool_summary.total, 1);
    assert_eq!(result.tool_summary.succeeded, 1);
    assert_eq!(result.tool_summary.failed, 0);

    let events = drain(receiver).await;
    let kinds = kinds(&events);
    for required in [
        AgentEventKind::ToolCallRequested,
        AgentEventKind::ToolCallAuthorized,
        AgentEventKind::ToolCallStarted,
        AgentEventKind::ToolCallCompleted,
    ] {
        assert!(kinds.contains(&required), "missing {required:?}");
    }
    // Monotonic sequence across the whole run.
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.seq, index as u64);
    }
    // Tool events correlate to their model request.
    let requested = events
        .iter()
        .find(|event| event.kind == AgentEventKind::ToolCallRequested)
        .unwrap();
    assert_eq!(requested.tool_call_id.as_deref(), Some("c1"));
    assert!(requested.model_request_id.is_some());
}

#[tokio::test]
async fn provider_failure_is_fail_closed_with_one_journaled_attempt() {
    let (_dir, store, gateway) = stack(vec![ScriptedResponse::failing("boom")]);
    let (sink, _receiver) = mm_agent::AgentEventSink::for_test();
    let result = YoagentLoop::new(gateway)
        .run(
            request("run-fail", "hi"),
            mock_services(vec![]),
            sink,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(result.termination, TerminationReason::ProviderFailure);

    // No yoagent-side retry, no fallback: exactly one journaled attempt.
    let logged = store.events(SESSION, 1, None).unwrap();
    let requests = logged
        .iter()
        .filter(|event| event.event_type.as_str() == "llm.request")
        .count();
    assert_eq!(requests, 1);
    assert!(
        logged
            .iter()
            .any(|event| event.event_type.as_str() == "llm.error")
    );
    assert!(
        !logged
            .iter()
            .any(|event| event.event_type.as_str() == "llm.response")
    );
}

#[tokio::test]
async fn pre_cancelled_run_fails_fast_as_cancelled() {
    let (_dir, _store, gateway) = stack(vec![ScriptedResponse::text("never seen")]);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let (sink, _receiver) = mm_agent::AgentEventSink::for_test();
    let error = YoagentLoop::new(gateway)
        .run(
            request("run-cancel", "hi"),
            mock_services(vec![]),
            sink,
            cancel,
        )
        .await
        .unwrap_err();
    assert_eq!(error, mm_agent::AgentLoopError::Cancelled);
}

#[tokio::test]
async fn iteration_budget_maps_to_max_iterations() {
    let (_dir, _store, gateway) = stack(vec![
        ScriptedResponse::text("checking").with_tool_calls(vec![ProviderToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: r#"{"command": "ls"}"#.into(),
        }]),
        ScriptedResponse::text("all done"),
    ]);
    let mut req = request("run-budget", "list files");
    req.limits.max_iterations = 1;
    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = YoagentLoop::new(gateway)
        .run(req, mock_services(vec![]), sink, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(result.termination, TerminationReason::MaxIterations);
    let events = drain(receiver).await;
    assert!(kinds(&events).contains(&AgentEventKind::BudgetExhausted));
}

#[tokio::test]
async fn denied_tools_are_structured_denials_not_failures() {
    use mm_agent::{AgentRunServices, MockPolicy};
    let (_dir, _store, gateway) = stack(vec![
        ScriptedResponse::text("checking").with_tool_calls(vec![ProviderToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: r#"{"command": "ls"}"#.into(),
        }]),
        ScriptedResponse::text("fine, no tools then"),
    ]);
    let services = AgentRunServices {
        policy: Arc::new(MockPolicy::deny(vec!["bash".into()])),
        ..mock_services(vec![])
    };
    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = YoagentLoop::new(gateway)
        .run(
            request("run-deny", "list files"),
            services,
            sink,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(result.tool_summary.denied, 1);
    assert_eq!(result.tool_summary.succeeded, 0);
    assert_eq!(result.tool_summary.failed, 0);
    let events = drain(receiver).await;
    assert!(kinds(&events).contains(&AgentEventKind::ToolCallDenied));
}

#[tokio::test]
async fn executor_errors_are_distinct_tool_failures() {
    use mm_agent::{AgentLoopError, ToolCall, ToolExecutor, ToolResult};
    #[derive(Debug)]
    struct RejectAll;
    #[async_trait::async_trait]
    impl ToolExecutor for RejectAll {
        async fn execute(
            &self,
            call: ToolCall,
            _cancel: CancellationToken,
        ) -> Result<ToolResult, AgentLoopError> {
            Ok(ToolResult {
                tool_call_id: call.id,
                log: None,
                ok: false,
                payload: serde_json::json!({"error": "bad args"}),
                error: Some("bad args".into()),
            })
        }
    }
    let (_dir, _store, gateway) = stack(vec![
        ScriptedResponse::text("checking").with_tool_calls(vec![ProviderToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: r#"{"command": "ls"}"#.into(),
        }]),
        ScriptedResponse::text("that failed"),
    ]);
    let services = mm_agent::AgentRunServices {
        tools: Arc::new(RejectAll),
        ..mock_services(vec![])
    };
    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = YoagentLoop::new(gateway)
        .run(
            request("run-err", "list files"),
            services,
            sink,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(result.tool_summary.failed, 1);
    assert_eq!(result.tool_summary.succeeded, 0);
    let events = drain(receiver).await;
    assert!(kinds(&events).contains(&AgentEventKind::ToolCallFailed));
}

#[test]
fn capability_contract_is_honest() {
    // Parallel execution must be refused explicitly, never silently run
    // sequentially behind the caller's back.
    let required = RequiredCapabilities {
        parallel_tools: true,
        ..Default::default()
    };
    let error = mm_agent_yoagent::check_capabilities(&required).unwrap_err();
    assert!(error.to_string().contains("parallel_tools"));
    assert!(mm_agent_yoagent::check_capabilities(&RequiredCapabilities::default()).is_ok());
    assert_eq!(
        mm_agent_yoagent::YoagentLoop::model_gateway(),
        "agentstream"
    );
}

#[test]
fn registry_resolution_validates_capabilities() {
    let (_dir, _store, gateway) = stack(vec![]);
    let mut registry = mm_agent::AgentLoopRegistry::new();
    registry.register(Arc::new(YoagentLoop::new(gateway)));
    let resolved = registry
        .resolve(
            &AgentLoopId::new("yoagent"),
            &RequiredCapabilities::default(),
        )
        .unwrap();
    assert!(!resolved.capabilities().parallel_tools);
    assert!(resolved.capabilities().context_refresh);
    let error = registry
        .resolve(
            &AgentLoopId::new("yoagent"),
            &RequiredCapabilities {
                parallel_tools: true,
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("parallel_tools"));
}
