//! One live turn through the real yoagent loop (`YoagentLoop` + live `LlmGateway`).
//!
//! This closes primitive report gap 2: until now the production yoagent loop
//! had only ever been driven by the scripted `MockClient`. Here a single
//! text-only turn goes through the real `agent_loop()` with the live model
//! (`LIVE_MODEL`, temp default) via the O14 gateway path — provider bridge,
//! event drain, terminal mapping, and Agentstream journaling all live.
//!
//! Pass: termination is `ModelStop`, the reply is non-empty, the normalized
//! event stream contains `RunStarted` + `Terminated`, and the journal holds
//! exactly one `agent.yoagent`-strategy `llm.request` plus its `llm.response`.
//! Live spend is asserted against a $1.00 ceiling. Skip contract (§0.7): needs
//! `MM_LIVE_EVAL=1` and a configured provider, else prints the typed reason.

use mm_agent::{
    mock_services, AgentEvent, AgentEventKind, AgentLoop, AgentLoopId, AgentMessage,
    AgentRunRequest, ContextRefreshPolicy, EnvAttachment, EnvRetention, ModelHandle,
    RequiredCapabilities, ResolvedToolSet, RunId, RunLimits, TerminationReason,
};
use mm_agent_yoagent::YoagentLoop;
use mm_core::SessionId;
use mm_live_eval::{
    append_report_eval, live_gateway, load_config, skip_reason, write_fixture, LIVE_MODEL,
};
use tokio_util::sync::CancellationToken;

/// $1.00 = 1_000_000 micros. One text-only turn costs a few cents.
const LV12_BUDGET_MICROS: i64 = 1_000_000;

const SESSION: &str = "live-eval";

async fn drain(mut receiver: tokio::sync::mpsc::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    events
}

#[tokio::test]
async fn live_turn_through_yoagent_loop() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    // Capability gate first: the registry refuses unsupported configs instead
    // of silently degrading — same honesty check as the mock suite.
    {
        let mut registry = mm_agent::AgentLoopRegistry::new();
        registry.register(std::sync::Arc::new(YoagentLoop::new(gateway.clone())));
        let resolved = registry
            .resolve(
                &AgentLoopId::new("yoagent"),
                &RequiredCapabilities::default(),
            )
            .expect("yoagent must resolve default capabilities");
        assert!(!resolved.capabilities().parallel_tools);
    }

    let request = AgentRunRequest {
        run_id: RunId::new("live-yoagent-turn-1"),
        session_id: SessionId::new(SESSION),
        turn_id: None,
        messages: vec![AgentMessage::user(
            "Reply with the single word READY and nothing else.",
        )],
        model: ModelHandle::Profile(LIVE_MODEL.into()),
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
    };

    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = YoagentLoop::new(gateway)
        .run(
            request,
            mock_services(vec![]),
            sink,
            CancellationToken::new(),
        )
        .await
        .expect("live yoagent turn failed");

    let wall_ms = started.elapsed().as_millis() as u64;
    let events = drain(receiver).await;
    let kinds: Vec<AgentEventKind> = events.iter().map(|event| event.kind).collect();
    let reply: String = result
        .messages
        .iter()
        .map(|message| message.text_content(false))
        .collect::<Vec<_>>()
        .join(" ");

    // Journal correlation: exactly one request under the agent.yoagent
    // strategy, then its terminal response — the gateway owns retry, the loop
    // adds none.
    let logged = store.events(SESSION, 1, None).unwrap();
    let request_event = logged
        .iter()
        .find(|event| event.event_type.as_str() == "llm.request")
        .expect("agentstream must journal the request");
    let request_count = logged
        .iter()
        .filter(|event| event.event_type.as_str() == "llm.request")
        .count();
    let has_response = logged
        .iter()
        .any(|event| event.event_type.as_str() == "llm.response");
    let strategy = request_event.data["strategy"]
        .as_str()
        .unwrap_or("")
        .to_string();

    let pass = result.termination == TerminationReason::ModelStop
        && !reply.trim().is_empty()
        && kinds.contains(&AgentEventKind::RunStarted)
        && kinds.contains(&AgentEventKind::Terminated)
        && request_count == 1
        && has_response
        && strategy == "agent.yoagent";
    let verdict = if pass { "pass" } else { "fail" };
    eprintln!(
        "live yoagent turn: termination={:?} reply={reply:?} strategy={strategy} requests={request_count} events={} wall={wall_ms}ms",
        result.termination,
        events.len(),
    );

    // Real spend: the loop's `AgentRunResult.usage` carries no cost (the
    // drain maps cost 0 by construction), so price the run's real token
    // counts with the committed config rates — the same function the gateway
    // uses — instead of asserting against a vacuous zero.
    let spec = load_config()
        .ok()
        .and_then(|config| config.model(LIVE_MODEL).cloned());
    let priced_micros = spec
        .as_ref()
        .map(|model| model.cost_micros(result.usage.tokens_in, result.usage.tokens_out));
    let within_budget = priced_micros.is_some_and(|micros| micros <= LV12_BUDGET_MICROS);

    let fixture = serde_json::json!({
        "eval": "live_turn_through_yoagent_loop",
        "model": LIVE_MODEL,
        "reply": reply,
        "termination": format!("{:?}", result.termination),
        "strategy": strategy,
        "llm_requests": request_count,
        "has_response": has_response,
        "event_kinds": kinds.iter().map(|k| format!("{k:?}")).collect::<Vec<_>>(),
        "usage": result.usage,
        "priced_cost_micros": priced_micros,
        "budget_micros": LV12_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("lv12_yoagent_turn", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "live_turn_through_yoagent_loop",
        "verdict": verdict,
        "runs": 1,
        "termination": format!("{:?}", result.termination),
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv12", eval).expect("report write failed");
    eprintln!("live yoagent turn {verdict} → {}", path.display());

    assert!(
        within_budget,
        "live turn priced cost {priced_micros:?} exceeds budget {LV12_BUDGET_MICROS}"
    );
    assert_eq!(
        result.termination,
        TerminationReason::ModelStop,
        "text-only live turn must end as ModelStop"
    );
    assert!(!reply.trim().is_empty(), "live turn returned empty text");
    assert!(
        kinds.contains(&AgentEventKind::RunStarted),
        "event stream must contain RunStarted"
    );
    assert!(
        kinds.contains(&AgentEventKind::Terminated),
        "event stream must contain Terminated"
    );
    assert_eq!(request_count, 1, "exactly one journaled llm.request");
    assert!(has_response, "journal must hold the llm.response");
    assert_eq!(
        strategy, "agent.yoagent",
        "journal strategy must be agent.yoagent"
    );
}
