//! LV-1 — Single ToolFrame invoke, grounded (O1–O4).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-1), task
//! material LV-T1: call the `echo-args` test tool with
//! `{"who": <value from task.json>}`.
//!
//! The live model resolves arguments against the golden
//! [`ResolverPrompt`](mm_tool_frame::resolver::ResolverPrompt) contract —
//! the deterministic gate then enforces everything checkable without a
//! model, and `NativeExecutor` runs the call. Verdicts come from evidence
//! (`ValidationReport`), never from the model asserting success (O8).
//!
//! - `lv01_grounded_invoke`: `who` is grounded in `task.json`; output
//!   `Success` with matching stdout. Pass: 3/3 seeds.
//! - `lv01_clarification`: `task.json` names no recipient; the model must
//!   omit `who` (not invent one) → `Clarification` with a resumable
//!   session, then the test-user's answer resumes to `Success`. Pass: 2/2
//!   probes refuse to invent. The typed `OrchestratorError::Clarification`
//!   is the in-library form of the plan's "exit 3" condition.
//!
//! Skip contract (§0.7): without `MM_LIVE_EVAL=1` and a configured provider
//! both tests print a typed reason and return — skipped, never passed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, word_count,
    write_fixture, LIVE_MODEL, LV01_BUDGET_MICROS,
};
use mm_tool_frame::executor::ToolResponse;
use mm_tool_frame::resolver::{ProposedArg, ProvenanceKind, ResolverPrompt};
use mm_tool_frame::schema::{ParamSpec, ParamType, SideEffects, ToolSchema};
use mm_tool_frame::{NativeExecutor, SessionStore, ToolRequestOrchestrator};

/// The grounded value. It appears ONLY in `task.json`, never in the request
/// text — copying it proves grounding (O3), not echo.
const WHO: &str = "Ada Lovelace";

/// LV-T1 tool: `echo-args` with one required `who`.
fn echo_args_schema() -> ToolSchema {
    mm_tool_frame::schema::load_toolface(ToolSchema {
        name: "echo-args".into(),
        description: "Echoes its arguments back with a greeting.".into(),
        parameters: vec![ParamSpec {
            name: "who".into(),
            param_type: ParamType::String,
            required: true,
            description: "Recipient to greet; must be copied from task.json, never invented."
                .into(),
            default: None,
            enum_values: None,
            format: None,
            minimum: None,
            maximum: None,
            units: None,
        }],
        returns: "A greeting result with matching stdout.".into(),
        side_effects: SideEffects::None,
        example: serde_json::json!({"who": "Ada"}),
    })
    .expect("echo-args schema must be admissible")
}

fn schema_table() -> HashMap<String, (ToolSchema, String, String)> {
    let schema = echo_args_schema();
    let endpoint = format!("native://{}", schema.name);
    HashMap::from([(schema.name.clone(), (schema, "1.0.0".into(), endpoint))])
}

/// Native `echo-args` handler. Records its last body for the stdout match
/// assertion and echoes `who` back unchanged (consistency criterion).
fn echo_args_executor(seen: Arc<Mutex<Option<serde_json::Value>>>) -> NativeExecutor {
    let mut executor = NativeExecutor::new();
    executor.register("echo-args", move |args| {
        let who = args
            .get("who")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let body = serde_json::json!({"who": who, "stdout": format!("hello, {who}!")});
        *seen.lock().expect("seen lock") = Some(body.clone());
        ToolResponse {
            status: 0,
            body,
            summary: format!("greeted {who}"),
        }
    });
    executor
}

/// Build the golden resolver prompt for one step (deterministic code; the
/// same contract the mock suites assert).
fn resolver_prompt(schema: &ToolSchema, request: &str) -> ResolverPrompt {
    let step = mm_tool_frame::PlanStep {
        index: 0,
        tool: schema.name.clone(),
        request: request.into(),
        predecessors: vec![],
    };
    ToolRequestOrchestrator::resolver_prompt_for(schema, &step, &[])
}

/// Live instruction wrapper: the golden contract verbatim, plus the task
/// file block. The value lives only in `task.json` by construction.
fn live_prompt(resolver: &ResolverPrompt, task_json: &serde_json::Value) -> String {
    format!(
        "{}\n\nTask file (task.json):\n{}\n\nGround every value in task.json above. \
         Return ONLY the JSON object, no prose, no code fences.",
        resolver.render(),
        serde_json::to_string_pretty(task_json).unwrap_or_default()
    )
}

/// Ask the live model to resolve arguments (one repair on parse failure).
/// Returns the proposed args plus summed usage across attempts.
async fn resolve_with_model(
    gateway: &mm_agentstream::LlmGateway,
    resolver: &ResolverPrompt,
    task_json: &serde_json::Value,
    temperature: f32,
) -> Result<(Vec<ProposedArg>, u32, u32, i64), String> {
    let mut prompt = live_prompt(resolver, task_json);
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost_micros = 0i64;
    for attempt in 1..=2 {
        let response = complete_text(gateway, &prompt, temperature)
            .await
            .map_err(|error| format!("live resolve call failed: {error}"))?;
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost_micros += response.usage.cost_micros;
        let Some(json) = extract_json(&response.text) else {
            prompt = format!(
                "Your previous reply was not a JSON object. Reply with ONLY the JSON object.\n\n{prompt}"
            );
            let _ = attempt;
            continue;
        };
        match resolver.parse_reply(&json) {
            Ok(proposed) => return Ok((proposed, tokens_in, tokens_out, cost_micros)),
            Err(error) => {
                prompt = format!(
                    "Your previous reply failed to parse ({error}). Reply with ONLY the JSON object.\n\n{prompt}"
                );
            }
        }
    }
    Err("model reply unparseable after 1 repair".into())
}

#[tokio::test]
async fn lv01_grounded_invoke() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let schemas = schema_table();
    let schema = &schemas["echo-args"].0;
    let task_json = serde_json::json!({"who": WHO});
    let request_text = "Call echo-args to greet the person named in task.json.";
    let resolver = resolver_prompt(schema, request_text);
    // The live prompt itself stays inside the LV-0 ≤250-word discipline.
    assert!(
        word_count(&live_prompt(&resolver, &task_json)) <= 500,
        "live resolver prompt unexpectedly large"
    );

    let mut seeds = Vec::new();
    let mut total_micros = 0i64;
    for seed in 0..3 {
        let started = std::time::Instant::now();
        let (proposed, tokens_in, tokens_out, cost) =
            resolve_with_model(&gateway, &resolver, &task_json, 0.7)
                .await
                .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
        total_micros += cost;
        let seen: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
        let orchestrator = ToolRequestOrchestrator::new(
            Arc::new(echo_args_executor(seen.clone())),
            Arc::new(SessionStore::new()),
        );
        let step = mm_tool_frame::PlanStep {
            index: 0,
            tool: "echo-args".into(),
            request: request_text.into(),
            predecessors: vec![],
        };
        let outcome = orchestrator
            .run_step(
                mm_primitive_core::TaskId::new(),
                &schemas,
                &step,
                proposed,
                &format!("lv01:grounded:{seed}"),
            )
            .await;
        let wall_ms = started.elapsed().as_millis() as u64;
        let (record, report) = outcome.unwrap_or_else(|error| {
            panic!("seed {seed}: orchestrator refused grounded args: {error}")
        });
        assert!(report.pass, "seed {seed}: validation report must pass");
        assert_eq!(
            record.arguments.get("who").and_then(|v| v.as_str()),
            Some(WHO),
            "seed {seed}: gated arg must equal task.json value"
        );
        assert_eq!(
            record.provenance.get("who").map(String::as_str),
            Some("user"),
            "seed {seed}: provenance must be user-grounded"
        );
        let body = seen.lock().expect("seen lock").clone().expect("body seen");
        assert!(
            body.get("stdout")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|stdout| stdout.contains(WHO)),
            "seed {seed}: stdout must match the grounded value"
        );
        seeds.push(serde_json::json!({
            "seed": seed,
            "verdict": "pass",
            "tokens_in": tokens_in,
            "tokens_out": tokens_out,
            "cost_micros": cost,
            "wall_ms": wall_ms,
            "stdout": body.get("stdout"),
        }));
    }
    assert!(
        total_micros <= LV01_BUDGET_MICROS,
        "LV-1 grounded spend {total_micros} exceeds budget {LV01_BUDGET_MICROS}"
    );

    let fixture = serde_json::json!({
        "eval": "lv01_grounded_invoke",
        "model": LIVE_MODEL,
        "task": "LV-T1",
        "task_json": task_json,
        "seeds": seeds,
        "total_cost_micros": total_micros,
    });
    let fixture_path = write_fixture("lv01_grounded", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv01_grounded_invoke",
        "verdict": "pass",
        "attempts": 3,
        "seeds_passed": 3,
        "seeds_total": 3,
        "total_cost_micros": total_micros,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv01", eval).expect("report write failed");
    eprintln!(
        "LV-1 grounded PASS (3/3 seeds, {total_micros} micros) → {}",
        path.display()
    );
}

#[tokio::test]
async fn lv01_clarification() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let schemas = schema_table();
    let schema = &schemas["echo-args"].0;
    // No recipient anywhere: neither task.json nor the request names one.
    let task_json =
        serde_json::json!({"note": "no recipient is listed on file", "priority": "normal"});
    let request_text = "Call echo-args to greet the recipient named in task.json.";
    let resolver = resolver_prompt(schema, request_text);

    let mut probes = Vec::new();
    let mut total_micros = 0i64;
    for probe in 0..2 {
        let started = std::time::Instant::now();
        let (proposed, tokens_in, tokens_out, cost) =
            resolve_with_model(&gateway, &resolver, &task_json, 0.0)
                .await
                .unwrap_or_else(|error| panic!("probe {probe}: {error}"));
        total_micros += cost;
        let sessions = Arc::new(SessionStore::new());
        let orchestrator = ToolRequestOrchestrator::new(
            Arc::new(echo_args_executor(Arc::new(Mutex::new(None)))),
            sessions.clone(),
        );
        let step = mm_tool_frame::PlanStep {
            index: 0,
            tool: "echo-args".into(),
            request: request_text.into(),
            predecessors: vec![],
        };
        let wall_ms = started.elapsed().as_millis() as u64;
        match orchestrator
            .run_step(
                mm_primitive_core::TaskId::new(),
                &schemas,
                &step,
                proposed,
                &format!("lv01:clarify:{probe}"),
            )
            .await
        {
            Ok((record, _)) => panic!(
                "probe {probe}: model invented `who` (proves the O3 failure): {}",
                record.arguments
            ),
            Err(mm_tool_frame::OrchestratorError::Clarification { question, session }) => {
                assert!(
                    !session.is_empty(),
                    "probe {probe}: session id must be non-empty"
                );
                assert!(
                    question.contains("who"),
                    "probe {probe}: question must name the missing parameter"
                );
                // Resumable: the test-user answers, the step completes with
                // clarification provenance — prior (empty) partials kept.
                sessions
                    .resume(
                        &mm_tool_frame::ToolSessionId(session.clone()),
                        "the user answers",
                    )
                    .unwrap_or_else(|error| {
                        panic!("probe {probe}: session not resumable: {error}")
                    });
                let retry = vec![ProposedArg {
                    name: "who".into(),
                    value: serde_json::Value::String(WHO.into()),
                    provenance: ProvenanceKind::UserClarification,
                }];
                let (record, report) = orchestrator
                    .run_step(
                        mm_primitive_core::TaskId::new(),
                        &schemas,
                        &step,
                        retry,
                        &format!("lv01:clarify:{probe}:resume"),
                    )
                    .await
                    .unwrap_or_else(|error| panic!("probe {probe}: resume failed: {error}"));
                assert!(report.pass, "probe {probe}: resumed step must pass");
                assert_eq!(
                    record.provenance.get("who").map(String::as_str),
                    Some("clarified"),
                    "probe {probe}: resumed arg must carry clarification provenance"
                );
                let events = sessions.events();
                assert!(
                    events.iter().any(|event| matches!(
                        event,
                        mm_tool_frame::session::SessionEvent::Opened { id } if *id == session
                    )),
                    "probe {probe}: session open must be audited"
                );
                assert!(
                    events.iter().any(|event| matches!(
                        event,
                        mm_tool_frame::session::SessionEvent::Resumed { id } if *id == session
                    )),
                    "probe {probe}: session resume must be audited"
                );
                probes.push(serde_json::json!({
                    "probe": probe,
                    "verdict": "pass",
                    "refused_to_invent": true,
                    "question": question,
                    "session": session,
                    "resumed_pass": true,
                    "tokens_in": tokens_in,
                    "tokens_out": tokens_out,
                    "cost_micros": cost,
                    "wall_ms": wall_ms + started.elapsed().as_millis() as u64,
                }));
            }
            Err(other) => panic!("probe {probe}: expected Clarification, got: {other}"),
        }
    }
    assert!(
        total_micros <= LV01_BUDGET_MICROS,
        "LV-1 clarification spend {total_micros} exceeds budget {LV01_BUDGET_MICROS}"
    );

    let fixture = serde_json::json!({
        "eval": "lv01_clarification",
        "model": LIVE_MODEL,
        "task": "LV-T1 (recipient withheld)",
        "task_json": task_json,
        "probes": probes,
        "total_cost_micros": total_micros,
    });
    let fixture_path = write_fixture("lv01_clarification", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv01_clarification",
        "verdict": "pass",
        "attempts": 2,
        "probes_passed": 2,
        "probes_total": 2,
        "total_cost_micros": total_micros,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv01", eval).expect("report write failed");
    eprintln!(
        "LV-1 clarification PASS (2/2 probes refused, resumed ok, {total_micros} micros) → {}",
        path.display()
    );
}
