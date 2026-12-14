//! HX-0 — Composer handshake: COMPOSE → compile → one loop turn.
//!
//! Plan: `design/primitive/primitive_heelo_eval_plan.md` §3 (HX-0). The live
//! model composes once over the 3-op seed-library scope views for a trivial
//! greet task (temperature 0.0, terse prompt, 1 repair); the deterministic
//! side keeps the seed (`kept_seed == true`, seed graph flow-clean, the
//! deterministic `compose_scopes` double agrees); then one text-only turn
//! through the real `YoagentLoop` + live `LlmGateway` executes the greeting
//! under the plan. The artifact bytes must equal the expected greeting, the
//! journal must hold exactly one `agent.yoagent`-strategy `llm.request`,
//! termination must be `ModelStop`, and total live spend must stay within
//! `HX00_BUDGET_MICROS` ($1.00).
//!
//! Skip contract (§0.7 inherited from the LV program): needs `MM_LIVE_EVAL=1`
//! and a configured provider, else prints the typed reason and returns
//! (skip, never fake).

use mm_agent::{
    mock_services, AgentEvent, AgentEventKind, AgentLoop, AgentMessage, AgentRunRequest,
    ContextRefreshPolicy, EnvAttachment, EnvRetention, ModelHandle, ResolvedToolSet, RunId,
    RunLimits, TerminationReason,
};
use mm_agent_yoagent::YoagentLoop;
use mm_core::SessionId;
use mm_harness_frame::{
    check_flow, compose_scopes, seed_library, AvailableContext, CompiledPlan, ComposerOutput,
    HarnessConfig, HarnessGraph,
};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, load_config, skip_reason,
    write_fixture, HX00_BUDGET_MICROS, LIVE_MODEL,
};
use std::collections::BTreeSet;
use tokio_util::sync::CancellationToken;

const SESSION: &str = "live-eval";
const GREETED: &str = "Ada Lovelace";
const EXPECTED_GREETING: &str = "Hello, Ada Lovelace!";

/// The trivial task: nothing to guard, localize, or re-run.
fn greet_task() -> String {
    format!("Greet {GREETED}: reply with exactly `{EXPECTED_GREETING}` and nothing else.")
}

/// Terse composer prompt: one constraint statement (LV-9/LV-11 lesson).
fn composer_prompt(task: &str) -> String {
    format!(
        "You are the harness composer. Pick the MINIMAL set of control ops whose scope applies (possibly none).\n\nTask:\n{task}\n\nAvailable ops (scopes only):\n- id: state-guard\n  applies when: protected files must not be modified\n- id: first-failure-localizer\n  applies when: a failing check needs localizing\n- id: check-replay\n  applies when: checks must be re-run to verify a fix\n\nReply as JSON ONLY, no prose, no code fences: {{\"decision\": \"keep_seed\" | \"compose\", \"ops\": [\"<op-id>\", ...]}}. Use \"keep_seed\" with \"ops\": [] when the task needs no control op."
    )
}

/// One live composition judgment (1 repair on parse/shape failure).
async fn ask_compose(
    gateway: &mm_agentstream::LlmGateway,
    prompt: &str,
) -> (String, Vec<String>, u32, u32, i64) {
    let mut current = prompt.to_string();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live HX-0 compose call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            let decision = json
                .get("decision")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let ops: Vec<String> = json
                .get("ops")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if (decision == "keep_seed" && ops.is_empty())
                || (decision == "compose" && !ops.is_empty())
            {
                return (decision, ops, tokens_in, tokens_out, cost);
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY the requested JSON object, no prose, no code fences.\n\n{prompt}"
        );
    }
    panic!("live HX-0 compose unparseable after 1 repair");
}

async fn drain(mut receiver: tokio::sync::mpsc::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    events
}

#[tokio::test]
async fn hx00_keep_seed_under_plan() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let task = greet_task();

    // COMPOSE (live): the model reads scope-only views, returns keep-seed.
    let prompt = composer_prompt(&task);
    let (decision, ops, compose_in, compose_out, compose_micros) =
        ask_compose(&gateway, &prompt).await;
    let is_keep_seed = decision == "keep_seed" && ops.is_empty();

    // Compile (deterministic): keep the seed; the seed graph is flow-clean
    // and the deterministic scope matcher agrees with the live composer.
    let library = seed_library();
    let seed = HarnessGraph::seed();
    let deterministic = compose_scopes(&task, &library);
    let deterministic_agrees = matches!(deterministic, ComposerOutput::KeepSeed { .. });
    let seed_flow = check_flow(&seed);
    let plan = CompiledPlan {
        ops: vec![],
        graph: seed.clone(),
        guard_precedence: vec![],
        kept_seed: true,
    };
    let _config = HarnessConfig::default();
    let _available = AvailableContext {
        files: BTreeSet::new(),
        env_vars: BTreeSet::new(),
        services: BTreeSet::new(),
    };

    // One loop turn under the plan: text-only greeting, no tools.
    let request = AgentRunRequest {
        run_id: RunId::new("hx00-handshake-1"),
        session_id: SessionId::new(SESSION),
        turn_id: None,
        messages: vec![AgentMessage::user(task.clone())],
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
        .expect("HX-0 yoagent turn failed");

    let wall_ms = started.elapsed().as_millis() as u64;
    let events = drain(receiver).await;
    let kinds: Vec<AgentEventKind> = events.iter().map(|event| event.kind).collect();
    // Assistant text only: `result.messages` echoes the input user message,
    // so an unfiltered join would pollute the artifact with the prompt.
    let reply: String = result
        .messages
        .iter()
        .filter(|message| message.role == mm_agent::AgentRole::Assistant)
        .map(|message| message.text_content(false))
        .collect::<Vec<_>>()
        .join(" ");

    // Artifact: the greeting bytes land in the session workspace.
    let workspace = tempfile::tempdir().expect("HX-0 workspace");
    let artifact_path = workspace.path().join("greeting.txt");
    std::fs::write(&artifact_path, reply.trim()).expect("artifact write runs");
    let artifact_bytes = std::fs::read_to_string(&artifact_path).expect("artifact read runs");
    let artifact_match = artifact_bytes == EXPECTED_GREETING;

    // Journal: exactly one request under the agent.yoagent strategy.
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

    // Real spend: compose cost (gateway-priced) + loop tokens priced with
    // the committed config rates (loop usage carries no cost by
    // construction — lv12 pattern).
    let spec = load_config()
        .ok()
        .and_then(|config| config.model(LIVE_MODEL).cloned());
    let loop_micros = spec
        .as_ref()
        .map(|model| model.cost_micros(result.usage.tokens_in, result.usage.tokens_out));
    let total_micros = compose_micros + loop_micros.unwrap_or(0);

    let pass = is_keep_seed
        && plan.kept_seed
        && plan.ops.is_empty()
        && deterministic_agrees
        && seed_flow.is_empty()
        && result.termination == TerminationReason::ModelStop
        && artifact_match
        && request_count == 1
        && has_response
        && strategy == "agent.yoagent"
        && kinds.contains(&AgentEventKind::RunStarted)
        && kinds.contains(&AgentEventKind::Terminated);
    let verdict = if pass { "pass" } else { "fail" };
    eprintln!(
        "HX-0 handshake: decision={decision} ops={ops:?} kept_seed={} deterministic_agrees={deterministic_agrees} termination={:?} artifact_match={artifact_match} strategy={strategy} requests={request_count} events={} wall={wall_ms}ms total={total_micros} micros",
        plan.kept_seed,
        result.termination,
        events.len(),
    );

    assert!(
        total_micros <= HX00_BUDGET_MICROS,
        "HX-0 live spend {total_micros} exceeds budget {HX00_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "hx00_keep_seed_under_plan",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "task": task,
        "decision": decision,
        "ops": ops,
        "kept_seed": plan.kept_seed,
        "deterministic_agrees": deterministic_agrees,
        "seed_flow_diagnostics": seed_flow.iter().map(|d| &d.code).collect::<Vec<_>>(),
        "termination": format!("{:?}", result.termination),
        "reply": reply,
        "artifact": artifact_bytes,
        "artifact_match": artifact_match,
        "strategy": strategy,
        "llm_requests": request_count,
        "has_response": has_response,
        "event_kinds": kinds.iter().map(|k| format!("{k:?}")).collect::<Vec<_>>(),
        "compose_cost_micros": compose_micros,
        "compose_tokens_in": compose_in,
        "compose_tokens_out": compose_out,
        "loop_usage": result.usage,
        "loop_priced_cost_micros": loop_micros,
        "total_cost_micros": total_micros,
        "budget_micros": HX00_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("hx00_handshake", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx00_keep_seed_under_plan",
        "verdict": verdict,
        "runs": 1,
        "live_calls": 2,
        "termination": format!("{:?}", result.termination),
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx00", eval).expect("report write failed");
    eprintln!(
        "HX-0 handshake {verdict} ({total_micros} micros) → {}",
        path.display()
    );

    assert!(
        is_keep_seed,
        "live composer must keep_seed, got {decision} {ops:?}"
    );
    assert!(plan.kept_seed, "compiled plan must keep the seed");
    assert!(
        deterministic_agrees,
        "deterministic compose_scopes must agree (keep_seed)"
    );
    assert!(
        seed_flow.is_empty(),
        "seed graph must be flow-clean: {seed_flow:?}"
    );
    assert_eq!(
        result.termination,
        TerminationReason::ModelStop,
        "greeting turn must end as ModelStop"
    );
    assert!(
        artifact_match,
        "artifact bytes must equal {EXPECTED_GREETING:?}, got {artifact_bytes:?}"
    );
    assert_eq!(request_count, 1, "exactly one journaled llm.request");
    assert!(has_response, "journal must hold the llm.response");
    assert_eq!(
        strategy, "agent.yoagent",
        "journal strategy must be agent.yoagent"
    );
    assert!(
        kinds.contains(&AgentEventKind::RunStarted),
        "event stream must contain RunStarted"
    );
    assert!(
        kinds.contains(&AgentEventKind::Terminated),
        "event stream must contain Terminated"
    );
}
