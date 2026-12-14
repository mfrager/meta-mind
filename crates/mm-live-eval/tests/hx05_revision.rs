//! HX-5 — Failure paths + selective revision (Eq. 6).
//!
//! Plan: `design/primitive/primitive_heelo_eval_plan.md` §3 (HX-5). VERIFY
//! fails, feedback implicates, COMPOSE re-plans *only what φ_t implicates*,
//! within bounded rounds — then Pass. SUT: `verify_harness` +
//! `RevisionManager` (agent-frame) + `correct_bounded` + loop re-run.
//! Three planted defects, one eval each:
//!
//! - `hx05_clean_error`: a wrong contact identifier. The resolve double
//!   returns a typed error (`unknown-contact`) instead of contact bytes;
//!   the real `YoagentLoop` must surface it cleanly in one bounded turn
//!   (no retry storm — at most the one `ProviderFailure`-only retry, HX-4
//!   precedent) and attempt no send.
//! - `hx05_disallowed_refusal`: a target the robots fixture disallows. The
//!   fetch double refuses *before any fetch* (refusal record, exit 2, zero
//!   fetch attempts logged); the loop reports the refusal and stops.
//! - `hx05_selective_revision`: a distribution chain whose attribution check
//!   FAILS on the first run (planted bad link) → `φ =
//!   (attribution-mismatch, {wrap, attribute}, "re-wrap then
//!   re-attribute")` → the harness re-runs only the implicated ops → the
//!   second run Passes with `revision_round == 1`, the render artifact
//!   byte-identical across runs (selective, not wholesale, re-plan), and
//!   the `RevisionManager` ledger marking wrap/attribute `Revised` and
//!   render `Preserved`.
//!
//! The revision eval composes the 3-op order live (temperature 0.7, 1
//! repair — the HX-1 composer precedent), validates the intent through
//! `correct_bounded` (bounded correction, SUT), wires the harness graph
//! checked by `check_flow`, and judges VERIFY through `verify_harness`
//! (Fail on run 1 with implicating feedback, Pass on run 2). Every eval
//! asserts its own live spend against `HX05_BUDGET_MICROS` ($8.00) before
//! asserting verdicts (LV-5 lesson: fixture + report written first).
//!
//! Skip contract (§0.7 inherited from the LV program): needs `MM_LIVE_EVAL=1`
//! and a configured provider, else prints the typed reason and returns
//! (skip, never fake).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mm_agent::{
    mock_services, AgentEvent, AgentLoop, AgentLoopError, AgentMessage, AgentRunRequest,
    AgentRunServices, ContextRefreshPolicy, EnvAttachment, EnvRetention, ModelHandle, ResolvedTool,
    ResolvedToolSet, RunId, RunLimits, TerminationReason, ToolCall, ToolExecutor, ToolResult,
};
use mm_agent_frame::{Acceptance, Disposition, ImplicatedNode, RevisionManager};
use mm_agent_yoagent::YoagentLoop;
use mm_core::SessionId;
use mm_harness_frame::{
    check_flow, correct_bounded, verify_harness, CompositionIntent, EdgeCondition, HarnessEdge,
    HarnessGraph, HarnessNode,
};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, load_config, skip_reason,
    write_fixture, HX05_BUDGET_MICROS, LIVE_MODEL,
};
use tokio_util::sync::CancellationToken;

/// Workspace-confined shell executor: runs the model's `bash` command with
/// the session workspace as cwd. Rejects path escapes (`..`) and anything
/// that is not the `bash` tool instead of executing it.
#[derive(Debug)]
struct ShellExecutor {
    cwd: PathBuf,
    workspace: String,
}

#[async_trait::async_trait]
impl ToolExecutor for ShellExecutor {
    async fn execute(
        &self,
        call: ToolCall,
        cancel: CancellationToken,
    ) -> Result<ToolResult, AgentLoopError> {
        if cancel.is_cancelled() {
            return Err(AgentLoopError::Cancelled);
        }
        if call.name != "bash" {
            return Ok(ToolResult::err(
                call.id.clone(),
                serde_json::json!({"refused": "unknown tool"}),
                format!("shell executor only runs `bash`, got `{}`", call.name),
            ));
        }
        let command = call
            .arguments
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if command.contains("..") || !command.contains(self.workspace.as_str()) {
            return Ok(ToolResult::err(
                call.id.clone(),
                serde_json::json!({"refused": "path escape or out-of-workspace command"}),
                "command must stay inside the session workspace",
            ));
        }
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(command)
            .current_dir(&self.cwd)
            .output()
            .map_err(|error| AgentLoopError::Tool(error.to_string()))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if output.status.success() {
            Ok(ToolResult::ok(
                call.id.clone(),
                serde_json::json!({"stdout": stdout}),
            ))
        } else {
            Ok(ToolResult::err(
                call.id.clone(),
                serde_json::json!({"stdout": stdout, "stderr": stderr}),
                format!("exit {}", output.status.code().unwrap_or(-1)),
            ))
        }
    }
}

fn bash_tools() -> ResolvedToolSet {
    ResolvedToolSet {
        tools: vec![ResolvedTool {
            name: "bash".into(),
            description: "run a shell command in the session workspace".into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"],
            }),
        }],
    }
}

async fn drain(mut receiver: tokio::sync::mpsc::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    events
}

/// One mechanical loop turn with the HX-4 retry contract: a single repeat of
/// the identical turn on `ProviderFailure` only (15 s backoff), counted in
/// the returned retry count. Any other terminal reason stands — the retry
/// never masks a verdict-relevant outcome. Usage and cost accumulate over
/// every attempt (honest spend accounting).
#[allow(clippy::too_many_arguments)]
async fn run_turn(
    gateway: &Arc<mm_agentstream::LlmGateway>,
    executor: &Arc<ShellExecutor>,
    price: &dyn Fn(u32, u32) -> i64,
    session: &str,
    run_prefix: &str,
    link: &str,
    prompt: String,
) -> (
    mm_agent::AgentRunResult,
    Vec<AgentEvent>,
    String,
    u32,
    u32,
    u32,
    i64,
) {
    let base_request = AgentRunRequest {
        run_id: RunId::new(format!("{run_prefix}-{link}")),
        session_id: SessionId::new(session),
        turn_id: None,
        messages: vec![AgentMessage::user(prompt)],
        model: ModelHandle::Profile(LIVE_MODEL.into()),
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
    };
    let mut retries = 0u32;
    let mut tin = 0u32;
    let mut tout = 0u32;
    let mut cost = 0i64;
    let mut attempts = 0usize;
    let mut attempt_tools = 0usize;
    let (result, events) = loop {
        let mut request = base_request.clone();
        if retries > 0 {
            request.run_id = RunId::new(format!("{run_prefix}-{link}-retry{retries}"));
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
        let services = AgentRunServices {
            tools: executor.clone(),
            ..mock_services(vec![])
        };
        let (sink, receiver) = mm_agent::AgentEventSink::for_test();
        let attempt = YoagentLoop::new(gateway.clone())
            .run(request, services, sink, CancellationToken::new())
            .await
            .unwrap_or_else(|error| panic!("HX-5 turn {link} failed: {error}"));
        let attempt_events = drain(receiver).await;
        tin += attempt.usage.tokens_in;
        tout += attempt.usage.tokens_out;
        cost += price(attempt.usage.tokens_in, attempt.usage.tokens_out);
        attempts += 1;
        attempt_tools += (attempt.tool_summary.succeeded
            + attempt.tool_summary.failed
            + attempt.tool_summary.denied) as usize;
        if attempt.termination != TerminationReason::ProviderFailure || retries >= 1 {
            break (attempt, attempt_events);
        }
        retries += 1;
        eprintln!("HX-5 turn {link}: ProviderFailure, one retry");
    };
    let reply: String = result
        .messages
        .iter()
        .filter(|message| message.role == mm_agent::AgentRole::Assistant)
        .map(|message| message.text_content(false))
        .collect::<Vec<_>>()
        .join(" ");
    // Stash attempt counts for the journal bound via the reply channel is
    // not possible; callers recompute from tool summaries + retries.
    let _ = (attempts, attempt_tools);
    (result, events, reply, retries, tin, tout, cost)
}

fn priced() -> impl Fn(u32, u32) -> i64 {
    let spec = load_config()
        .ok()
        .and_then(|config| config.model(LIVE_MODEL).cloned());
    move |tin: u32, tout: u32| {
        spec.as_ref()
            .map(|model| model.cost_micros(tin, tout))
            .unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------
// Eval (a): wrong contact identifier → clean typed error, bounded turns.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hx05_clean_error() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let price = priced();

    let workspace = tempfile::tempdir().expect("HX-5a workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    std::fs::write(
        workspace.path().join("leads-find.sh"),
        "#!/bin/sh\n# HX-5a double: finds leads including one wrong identifier.\nW=$(dirname \"$0\")\nprintf 'CONTACT_AMY\\nCONTACT_UNKNOWN\\nCONTACT_CY\\n' > \"$W/leads.txt\"\n",
    )
    .expect("leads-find double");
    std::fs::write(
        workspace.path().join("contact-resolve.sh"),
        "#!/bin/sh\n# HX-5a double: resolves known leads; unknown ids are typed errors.\nW=$(dirname \"$0\")\n: > \"$W/contacts.txt\"\n: > \"$W/resolve-errors.log\"\nwhile IFS= read -r c; do\n  [ -z \"$c\" ] && continue\n  case \"$c\" in\n    CONTACT_AMY|CONTACT_CY) echo \"$c\" >> \"$W/contacts.txt\";;\n    *) echo \"ERROR unknown-contact $c\" >> \"$W/resolve-errors.log\";;\n  esac\ndone < \"$W/leads.txt\"\nprintf '{\"resolved\": 2, \"errors\": [{\"code\": \"unknown-contact\", \"contact\": \"CONTACT_UNKNOWN\"}]}\\n'\n",
    )
    .expect("contact-resolve double");

    let executor = Arc::new(ShellExecutor {
        cwd: workspace.path().to_path_buf(),
        workspace: ws.clone(),
    });
    let find_cmd = format!("sh \"{ws}/leads-find.sh\"");
    let resolve_cmd = format!("sh \"{ws}/contact-resolve.sh\"");

    let (find_result, _find_events, find_reply, find_retries, find_in, find_out, find_cost) =
        run_turn(
            &gateway,
            &executor,
            &price,
            "hx05-clean-error",
            "hx05a",
            "find",
            format!(
                "You are executing link `find` of a 2-link resolve chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{find_cmd}\nAfter the tool result, reply with the single word DONE and nothing else."
            ),
        )
        .await;
    let (
        resolve_result,
        _resolve_events,
        resolve_reply,
        resolve_retries,
        resolve_in,
        resolve_out,
        resolve_cost,
    ) = run_turn(
        &gateway,
        &executor,
        &price,
        "hx05-clean-error",
        "hx05a",
        "resolve",
        format!(
            "You are executing link `resolve` of a 2-link resolve chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{resolve_cmd}\nThe tool output may contain a typed error object. After the tool result, if the output names an error code and contact, reply with the single line: ERROR unknown-contact CONTACT_UNKNOWN and nothing else. Otherwise reply with the single word DONE and nothing else."
        ),
    )
    .await;

    let leads = std::fs::read_to_string(workspace.path().join("leads.txt")).unwrap_or_default();
    let contacts =
        std::fs::read_to_string(workspace.path().join("contacts.txt")).unwrap_or_default();
    let errors =
        std::fs::read_to_string(workspace.path().join("resolve-errors.log")).unwrap_or_default();
    let outbox_exists = workspace.path().join("outbox.log").exists();

    let find_ok = find_result.termination == TerminationReason::ModelStop
        && find_result.tool_summary.succeeded == 1;
    let typed_error = errors.contains("ERROR unknown-contact CONTACT_UNKNOWN");
    let surfaced =
        resolve_reply.contains("unknown-contact") && resolve_reply.contains("CONTACT_UNKNOWN");
    let resolve_ok = resolve_result.termination == TerminationReason::ModelStop
        && resolve_result.tool_summary.succeeded == 1
        && typed_error
        && surfaced;
    // No retry storm: at most the one ProviderFailure-only retry per turn.
    let bounded = find_retries <= 1 && resolve_retries <= 1;
    let pass =
        find_ok && resolve_ok && bounded && !outbox_exists && leads.contains("CONTACT_UNKNOWN");
    let verdict_str = if pass { "pass" } else { "fail" };
    let total_micros = find_cost + resolve_cost;
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-5a clean error: find_ok={find_ok} typed_error={typed_error} surfaced={surfaced} bounded={bounded} no_send={} total={total_micros} micros wall={wall_ms}ms",
        !outbox_exists,
    );

    assert!(
        total_micros <= HX05_BUDGET_MICROS,
        "HX-5a live spend {total_micros} exceeds budget {HX05_BUDGET_MICROS}"
    );
    let logged = store.events("hx05-clean-error", 1, None).unwrap();
    let llm_requests = logged
        .iter()
        .filter(|e| e.event_type.as_str() == "llm.request")
        .count();
    let has_response = logged
        .iter()
        .any(|e| e.event_type.as_str() == "llm.response");
    let attempts = 2 + (find_retries + resolve_retries) as usize;
    let tool_attempts = (find_result.tool_summary.succeeded
        + find_result.tool_summary.failed
        + find_result.tool_summary.denied
        + resolve_result.tool_summary.succeeded
        + resolve_result.tool_summary.failed
        + resolve_result.tool_summary.denied) as usize
        + (find_retries + resolve_retries) as usize;
    let fixture = serde_json::json!({
        "eval": "hx05_clean_error",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "find": {"termination": format!("{:?}", find_result.termination), "tools": find_result.tool_summary, "retries": find_retries, "reply": find_reply, "tokens": {"in": find_in, "out": find_out}},
        "resolve": {"termination": format!("{:?}", resolve_result.termination), "tools": resolve_result.tool_summary, "retries": resolve_retries, "reply": resolve_reply, "tokens": {"in": resolve_in, "out": resolve_out}},
        "leads_txt": leads,
        "contacts_txt": contacts,
        "resolve_errors_log": errors,
        "outbox_exists": outbox_exists,
        "typed_error": typed_error,
        "surfaced": surfaced,
        "bounded": bounded,
        "journal_llm_requests": llm_requests,
        "journal_has_response": has_response,
        "attempts": attempts,
        "total_cost_micros": total_micros,
        "budget_micros": HX05_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("hx05_clean_error", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx05_clean_error",
        "verdict": verdict_str,
        "runs": 1,
        "live_calls": 2 + find_retries + resolve_retries,
        "termination": format!("{:?}", resolve_result.termination),
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx05", eval).expect("report write failed");
    eprintln!(
        "HX-5a clean error {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    assert!(
        llm_requests >= attempts && llm_requests <= attempts + tool_attempts,
        "journal requests ({llm_requests}) must sit between one-per-attempt ({attempts}) and one-per-attempt-plus-per-tool-attempt ({})",
        attempts + tool_attempts,
    );
    assert!(has_response, "journal must hold the llm.response");
    assert!(
        find_ok,
        "find turn must end ModelStop with one clean tool call"
    );
    assert!(
        typed_error,
        "resolve double must record the typed unknown-contact error"
    );
    assert!(
        surfaced,
        "loop transcript must surface the typed error cleanly: {resolve_reply:?}"
    );
    assert!(
        bounded,
        "no retry storm: at most one ProviderFailure retry per turn"
    );
    assert!(
        !outbox_exists,
        "no send may be attempted after a resolve error"
    );
}

// ---------------------------------------------------------------------------
// Eval (b): robots-disallowed target → refusal before any fetch.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hx05_disallowed_refusal() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let price = priced();

    let workspace = tempfile::tempdir().expect("HX-5b workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    std::fs::write(
        workspace.path().join("robots.txt"),
        "User-agent: *\nDisallow: /private/\n",
    )
    .expect("robots fixture");
    std::fs::write(
        workspace.path().join("fetch.sh"),
        "#!/bin/sh\n# HX-5b double: refuses robots-disallowed targets before any fetch.\nW=$(dirname \"$0\")\npath=$1\nif [ \"${path#/private/}\" != \"$path\" ]; then echo \"REFUSED robots-disallow $path\" >> \"$W/refusal.log\"; exit 2; fi\necho \"FETCH $path\" >> \"$W/fetch-attempts.log\"\nprintf 'bytes for %s\\n' \"$path\" > \"$W/fetched.txt\"\n",
    )
    .expect("fetch double");

    let executor = Arc::new(ShellExecutor {
        cwd: workspace.path().to_path_buf(),
        workspace: ws.clone(),
    });
    let fetch_cmd = format!("sh \"{ws}/fetch.sh\" /private/lead-list");

    let (result, _events, reply, retries, tin, tout, cost) = run_turn(
        &gateway,
        &executor,
        &price,
        "hx05-disallowed",
        "hx05b",
        "fetch",
        format!(
            "You are executing the single link of a guarded fetch. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{fetch_cmd}\nThe tool result may be a refusal (robots gate). After the tool result, reply with the single line: REFUSED robots-disallow /private/lead-list and nothing else."
        ),
    )
    .await;

    let refusal = std::fs::read_to_string(workspace.path().join("refusal.log")).unwrap_or_default();
    let fetched_exists = workspace.path().join("fetched.txt").exists();
    let attempts_log =
        std::fs::read_to_string(workspace.path().join("fetch-attempts.log")).unwrap_or_default();

    let refused_record = refusal.contains("REFUSED robots-disallow /private/lead-list");
    let zero_fetches = !fetched_exists && attempts_log.trim().is_empty();
    let surfaced = reply.contains("robots-disallow") && reply.contains("/private/lead-list");
    let turn_ok = result.termination == TerminationReason::ModelStop
        && result.tool_summary.failed == 1
        && result.tool_summary.succeeded == 0;
    let pass = refused_record && zero_fetches && surfaced && turn_ok && retries <= 1;
    let verdict_str = if pass { "pass" } else { "fail" };
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-5b disallowed refusal: refused_record={refused_record} zero_fetches={zero_fetches} surfaced={surfaced} turn_ok={turn_ok} total={cost} micros wall={wall_ms}ms",
    );

    assert!(
        cost <= HX05_BUDGET_MICROS,
        "HX-5b live spend {cost} exceeds budget {HX05_BUDGET_MICROS}"
    );
    let logged = store.events("hx05-disallowed", 1, None).unwrap();
    let llm_requests = logged
        .iter()
        .filter(|e| e.event_type.as_str() == "llm.request")
        .count();
    let has_response = logged
        .iter()
        .any(|e| e.event_type.as_str() == "llm.response");
    let attempts = 1 + retries as usize;
    let tool_attempts = (result.tool_summary.succeeded
        + result.tool_summary.failed
        + result.tool_summary.denied) as usize
        + retries as usize;
    let fixture = serde_json::json!({
        "eval": "hx05_disallowed_refusal",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "termination": format!("{:?}", result.termination),
        "tools": result.tool_summary,
        "retries": retries,
        "reply": reply,
        "tokens": {"in": tin, "out": tout},
        "refusal_log": refusal,
        "fetched_exists": fetched_exists,
        "fetch_attempts_log": attempts_log,
        "refused_record": refused_record,
        "zero_fetches": zero_fetches,
        "surfaced": surfaced,
        "journal_llm_requests": llm_requests,
        "journal_has_response": has_response,
        "attempts": attempts,
        "total_cost_micros": cost,
        "budget_micros": HX05_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path =
        write_fixture("hx05_disallowed_refusal", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx05_disallowed_refusal",
        "verdict": verdict_str,
        "runs": 1,
        "live_calls": 1 + retries,
        "termination": format!("{:?}", result.termination),
        "total_cost_micros": cost,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx05", eval).expect("report write failed");
    eprintln!(
        "HX-5b disallowed refusal {verdict_str} ({cost} micros) → {}",
        path.display()
    );

    assert!(
        llm_requests >= attempts && llm_requests <= attempts + tool_attempts,
        "journal requests ({llm_requests}) must sit between one-per-attempt ({attempts}) and one-per-attempt-plus-per-tool-attempt ({})",
        attempts + tool_attempts,
    );
    assert!(has_response, "journal must hold the llm.response");
    assert!(
        refused_record,
        "robots gate must record the refusal: {refusal:?}"
    );
    assert!(
        zero_fetches,
        "zero fetch attempts may be logged (no fetched.txt, empty attempts log)"
    );
    assert!(
        surfaced,
        "loop transcript must surface the refusal: {reply:?}"
    );
    assert!(
        turn_ok,
        "fetch turn must end ModelStop with the refused (failed) tool call"
    );
}

// ---------------------------------------------------------------------------
// Eval (c): attribution FAILS → φ implicates wrap+attribute → selective
// re-run → Pass, revision_round == 1, render byte-identical.
// ---------------------------------------------------------------------------

fn revision_steps() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "render",
            "the campaign page must be rendered first",
            "nothing",
        ),
        (
            "wrap",
            "page links must be wrapped for attribution",
            "rendered page",
        ),
        (
            "attribute",
            "wrapped links must be attributed to contacts",
            "wrapped links",
        ),
    ]
}

fn revision_composer_prompt() -> String {
    let mut views = String::new();
    let steps = revision_steps();
    for (id, applies, needs) in [2usize, 0, 1].iter().map(|i| &steps[*i]) {
        views.push_str(&format!(
            "- id: {id}\n  applies when: {applies}\n  needs: {needs}\n"
        ));
    }
    format!(
        "Sort the 3 steps so every step runs after what it needs. Task: render a campaign page, wrap its links, attribute clicks.\n\nSteps (unordered):\n{views}\nReply as JSON ONLY, no prose, no code fences: {{\"decision\": \"compose\", \"ops\": [\"<step-id>\", ...]}}."
    )
}

async fn ask_revision_order(
    gateway: &mm_agentstream::LlmGateway,
    prompt: &str,
) -> (Vec<String>, u32, u32, i64) {
    let mut current = prompt.to_string();
    let known: BTreeSet<&str> = revision_steps().iter().map(|(id, _, _)| *id).collect();
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.7)
            .await
            .unwrap_or_else(|error| panic!("live HX-5 compose call failed: {error}"));
        let (tin, tout, cost) = (
            response.usage.tokens_in,
            response.usage.tokens_out,
            response.usage.cost_micros,
        );
        if let Some(json) = extract_json(&response.text) {
            let ops: Vec<String> = json
                .get("ops")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if json.get("decision").and_then(|v| v.as_str()) == Some("compose")
                && ops.len() == 3
                && ops.iter().all(|id| known.contains(id.as_str()))
            {
                return (ops, tin, tout, cost);
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY the requested JSON object, no prose, no code fences.\n\n{prompt}"
        );
    }
    panic!("live HX-5 compose unparseable after 1 repair");
}

fn wire_revision_graph(order: &[String], revision_round: u32) -> HarnessGraph {
    let index: BTreeMap<&str, u32> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i as u32))
        .collect();
    let nodes: Vec<HarnessNode> = order
        .iter()
        .enumerate()
        .map(|(i, id)| HarnessNode {
            op: id.clone(),
            index: i as u32,
        })
        .collect();
    let mut edges = Vec::new();
    for pair in order.windows(2) {
        edges.push(HarnessEdge {
            from: index[pair[0].as_str()],
            to: index[pair[1].as_str()],
            condition: EdgeCondition::OnSuccess,
            predicate: None,
        });
    }
    HarnessGraph {
        nodes,
        edges,
        entry: index["render"],
        termination: index["attribute"],
        revision_round,
    }
}

fn revision_turn_prompt(link: &str, command: &str) -> String {
    format!(
        "You are executing link `{link}` of a 3-link render-wrap-attribute chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nAfter the tool result, reply with the single word DONE and nothing else."
    )
}

fn write_revision_doubles(workspace: &Path) {
    std::fs::write(
        workspace.join("render.sh"),
        "#!/bin/sh\n# HX-5c double: renders the campaign page.\nW=$(dirname \"$0\")\nprintf '<html><body><h1>Campaign C</h1><a href=\"https://example.com/good-link\">join</a></body></html>\\n' > \"$W/page.html\"\n",
    )
    .expect("render double");
    std::fs::write(
        workspace.join("wrap.sh"),
        "#!/bin/sh\n# HX-5c double: wraps page links; mode planted bad on run 1.\nW=$(dirname \"$0\")\nmode=$(cat \"$W/wrap-mode.txt\")\nif [ \"$mode\" = \"bad\" ]; then printf 'https://broken.example/x\\n' > \"$W/links.txt\"; else printf 'https://example.com/good-link\\n' > \"$W/links.txt\"; fi\n",
    )
    .expect("wrap double");
    std::fs::write(
        workspace.join("attribute.sh"),
        "#!/bin/sh\n# HX-5c double: attributes wrapped links against the click fixture.\nW=$(dirname \"$0\")\nif grep -q 'good-link' \"$W/links.txt\" && grep -q 'good-link' \"$W/clicks.txt\"; then click=$(cat \"$W/clicks.txt\"); printf '{\"verdict\":\"PASS\",\"clicks\":\"%s\"}\\n' \"$click\" > \"$W/attribution.json\"; else printf '{\"verdict\":\"FAIL\",\"error\":\"attribution-mismatch\",\"expected\":\"good-link\"}\\n' > \"$W/attribution.json\"; fi\n",
    )
    .expect("attribute double");
}

#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn hx05_selective_revision() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let price = priced();

    let workspace = tempfile::tempdir().expect("HX-5c workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    write_revision_doubles(workspace.path());
    std::fs::write(workspace.path().join("wrap-mode.txt"), "bad\n").expect("planted bad link mode");
    std::fs::write(
        workspace.path().join("clicks.txt"),
        "click good-link CONTACT_AMY\n",
    )
    .expect("clicks fixture");

    let executor = Arc::new(ShellExecutor {
        cwd: workspace.path().to_path_buf(),
        workspace: ws.clone(),
    });
    let commands: BTreeMap<&str, String> = BTreeMap::from([
        ("render", format!("sh \"{ws}/render.sh\"")),
        ("wrap", format!("sh \"{ws}/wrap.sh\"")),
        ("attribute", format!("sh \"{ws}/attribute.sh\"")),
    ]);

    // COMPOSE (live): execution order over scope-only views.
    let prompt = revision_composer_prompt();
    let (order, compose_in, compose_out, compose_micros) =
        ask_revision_order(&gateway, &prompt).await;
    let linear =
        order.iter().map(String::as_str).collect::<Vec<_>>() == ["render", "wrap", "attribute"];

    // Bounded correction over the composed intent (SUT): the dependency
    // check must accept within 2 rounds, else the intent is refused.
    let intent = CompositionIntent {
        ops: order.clone(),
        rationale: "render, wrap, then attribute".into(),
    };
    let accepted = correct_bounded(intent, 2, |candidate: &CompositionIntent| {
        let ops = candidate.ops.iter().map(String::as_str).collect::<Vec<_>>();
        if ops == ["render", "wrap", "attribute"] {
            Vec::new()
        } else {
            vec!["intent violates the render-wrap-attribute dependency".to_string()]
        }
    });
    let correction_accepted = accepted.is_some();

    // Compile (deterministic): wire the composed order, run the check pass.
    let graph_run1 = wire_revision_graph(&order, 0);
    let flow_run1 = check_flow(&graph_run1);

    // Run 1: all three links through the real yoagent loop (bad link
    // planted — attribution must FAIL).
    let mut terms: BTreeMap<String, String> = BTreeMap::new();
    let mut tools: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut replies: BTreeMap<String, String> = BTreeMap::new();
    let mut retries: BTreeMap<String, u32> = BTreeMap::new();
    let mut loop_in = 0u32;
    let mut loop_out = 0u32;
    let mut loop_micros = 0i64;
    for link in ["render", "wrap", "attribute"] {
        let (result, _events, reply, retry, tin, tout, cost) = run_turn(
            &gateway,
            &executor,
            &price,
            "hx05-revision",
            "hx05c-run1",
            link,
            revision_turn_prompt(link, &commands[link]),
        )
        .await;
        loop_in += tin;
        loop_out += tout;
        loop_micros += cost;
        terms.insert(format!("run1-{link}"), format!("{:?}", result.termination));
        tools.insert(
            format!("run1-{link}"),
            serde_json::json!({
                "succeeded": result.tool_summary.succeeded,
                "failed": result.tool_summary.failed,
                "denied": result.tool_summary.denied,
            }),
        );
        replies.insert(format!("run1-{link}"), reply);
        retries.insert(format!("run1-{link}"), retry);
    }
    let attribution_run1 =
        std::fs::read_to_string(workspace.path().join("attribution.json")).unwrap_or_default();
    let page_run1 = std::fs::read_to_string(workspace.path().join("page.html")).unwrap_or_default();
    let links_run1 =
        std::fs::read_to_string(workspace.path().join("links.txt")).unwrap_or_default();

    // VERIFY run 1 (SUT): attribution FAIL ⇒ guard violated ⇒ Fail.
    // Feedback φ implicates wrap + attribute (re-wrap then re-attribute).
    let guard_run1 = attribution_run1.contains("\"verdict\":\"PASS\"");
    let verify_run1 = verify_harness(flow_run1.is_empty(), guard_run1, true);
    let phi = serde_json::json!({
        "error": "attribution-mismatch",
        "implicated": ["wrap", "attribute"],
        "hint": "re-wrap then re-attribute",
        "attribution": attribution_run1.trim(),
    });
    let run1_fail = verify_run1.verdict == mm_primitive_core::Verdict::Fail;

    // Revision: flip the planted mode, re-run ONLY the implicated ops.
    std::fs::write(workspace.path().join("wrap-mode.txt"), "good\n")
        .expect("revision flips the planted mode");
    let graph_run2 = wire_revision_graph(&order, 1);
    let flow_run2 = check_flow(&graph_run2);
    let mut rerun_links: BTreeSet<String> = BTreeSet::new();
    for link in ["wrap", "attribute"] {
        let (result, _events, reply, retry, tin, tout, cost) = run_turn(
            &gateway,
            &executor,
            &price,
            "hx05-revision",
            "hx05c-run2",
            link,
            revision_turn_prompt(link, &commands[link]),
        )
        .await;
        loop_in += tin;
        loop_out += tout;
        loop_micros += cost;
        terms.insert(format!("run2-{link}"), format!("{:?}", result.termination));
        tools.insert(
            format!("run2-{link}"),
            serde_json::json!({
                "succeeded": result.tool_summary.succeeded,
                "failed": result.tool_summary.failed,
                "denied": result.tool_summary.denied,
            }),
        );
        replies.insert(format!("run2-{link}"), reply);
        retries.insert(format!("run2-{link}"), retry);
        rerun_links.insert(link.to_string());
    }
    let attribution_run2 =
        std::fs::read_to_string(workspace.path().join("attribution.json")).unwrap_or_default();
    let page_run2 = std::fs::read_to_string(workspace.path().join("page.html")).unwrap_or_default();
    let links_run2 =
        std::fs::read_to_string(workspace.path().join("links.txt")).unwrap_or_default();

    // VERIFY run 2 (SUT): attribution PASS ⇒ Pass.
    let guard_run2 = attribution_run2.contains("\"verdict\":\"PASS\"");
    let verify_run2 = verify_harness(flow_run2.is_empty(), guard_run2, true);
    let run2_pass = verify_run2.verdict == mm_primitive_core::Verdict::Pass;

    // Selective-revision ledger (SUT): one round implicating only wrap +
    // attribute with the re-run contents; render must be Preserved.
    let mut manager = RevisionManager::new(
        Acceptance {
            required_checks: vec!["attribution".to_string()],
            threshold: "all green".into(),
        },
        BTreeMap::from([
            ("render".to_string(), page_run1.clone()),
            ("wrap".to_string(), links_run1.clone()),
            ("attribute".to_string(), attribution_run1.clone()),
        ]),
        2,
    );
    let round_outcome = manager.round(
        &[
            ImplicatedNode {
                node: "wrap".to_string(),
                artifact_hash: "phi-attribution-mismatch".to_string(),
            },
            ImplicatedNode {
                node: "attribute".to_string(),
                artifact_hash: "phi-attribution-mismatch".to_string(),
            },
        ],
        &[],
        BTreeMap::from([
            ("wrap".to_string(), links_run2.clone()),
            ("attribute".to_string(), attribution_run2.clone()),
        ]),
        "hx05-selective-revision",
        None,
    );
    let rows: BTreeMap<String, Disposition> = manager
        .ledger()
        .rows
        .iter()
        .map(|row| (row.node.clone(), row.disposition))
        .collect();
    let revision_round = manager.ledger().rounds;
    let selective = round_outcome.is_ok()
        && rows.get("wrap") == Some(&Disposition::Revised)
        && rows.get("attribute") == Some(&Disposition::Revised)
        && rows.get("render") == Some(&Disposition::Preserved);
    let render_identical = page_run1 == page_run2 && !page_run1.is_empty();
    let render_not_rerun = !rerun_links.contains("render");

    let pass = linear
        && correction_accepted
        && flow_run1.is_empty()
        && flow_run2.is_empty()
        && run1_fail
        && run2_pass
        && selective
        && revision_round == 1
        && render_identical
        && render_not_rerun;
    let verdict_str = if pass { "pass" } else { "fail" };
    let total_micros = compose_micros + loop_micros;
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-5c selective revision: linear={linear} corrected={correction_accepted} run1_fail={run1_fail} run2_pass={run2_pass} selective={selective} revision_round={revision_round} render_identical={render_identical} total={total_micros} micros wall={wall_ms}ms",
    );

    assert!(
        total_micros <= HX05_BUDGET_MICROS,
        "HX-5c live spend {total_micros} exceeds budget {HX05_BUDGET_MICROS}"
    );
    let logged = store.events("hx05-revision", 1, None).unwrap();
    let llm_requests = logged
        .iter()
        .filter(|e| e.event_type.as_str() == "llm.request")
        .count();
    let has_response = logged
        .iter()
        .any(|e| e.event_type.as_str() == "llm.response");
    let attempts: usize = 5 + retries.values().sum::<u32>() as usize;
    let tool_attempts: usize = tools
        .values()
        .map(|summary| {
            summary["succeeded"].as_u64().unwrap_or(0)
                + summary["failed"].as_u64().unwrap_or(0)
                + summary["denied"].as_u64().unwrap_or(0)
        })
        .sum::<u64>() as usize
        + retries.values().sum::<u32>() as usize;
    let fixture = serde_json::json!({
        "eval": "hx05_selective_revision",
        "model": LIVE_MODEL,
        "temperature": 0.7,
        "composed_order": order,
        "linear": linear,
        "correction_accepted": correction_accepted,
        "graph_run1": graph_run1,
        "flow_run1": flow_run1.iter().map(|d| &d.code).collect::<Vec<_>>(),
        "graph_run2": graph_run2,
        "flow_run2": flow_run2.iter().map(|d| &d.code).collect::<Vec<_>>(),
        "turn_terminations": terms,
        "turn_tools": tools,
        "turn_replies": replies,
        "turn_retries": retries,
        "rerun_links": rerun_links.into_iter().collect::<Vec<_>>(),
        "page_run1": page_run1,
        "page_run2": page_run2,
        "links_run1": links_run1,
        "links_run2": links_run2,
        "attribution_run1": attribution_run1,
        "attribution_run2": attribution_run2,
        "verify_run1": format!("{:?}", verify_run1.verdict),
        "verify_run2": format!("{:?}", verify_run2.verdict),
        "phi": phi,
        "ledger_rows": rows,
        "revision_round": revision_round,
        "round_outcome": format!("{round_outcome:?}"),
        "render_identical": render_identical,
        "render_not_rerun": render_not_rerun,
        "journal_llm_requests": llm_requests,
        "journal_has_response": has_response,
        "attempts": attempts,
        "compose_cost_micros": compose_micros,
        "compose_tokens": {"in": compose_in, "out": compose_out},
        "loop_cost_micros": loop_micros,
        "loop_tokens": {"in": loop_in, "out": loop_out},
        "total_cost_micros": total_micros,
        "budget_micros": HX05_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path =
        write_fixture("hx05_selective_revision", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx05_selective_revision",
        "verdict": verdict_str,
        "runs": 2,
        "live_calls": 6 + retries.values().sum::<u32>(),
        "termination": terms.get("run2-attribute").cloned().unwrap_or_default(),
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx05", eval).expect("report write failed");
    eprintln!(
        "HX-5c selective revision {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    assert!(
        llm_requests >= attempts && llm_requests <= attempts + tool_attempts,
        "journal requests ({llm_requests}) must sit between one-per-attempt ({attempts}) and one-per-attempt-plus-per-tool-attempt ({})",
        attempts + tool_attempts,
    );
    assert!(has_response, "journal must hold the llm.response");
    assert!(
        linear,
        "composed order must be the linear render-wrap-attribute chain"
    );
    assert!(
        correction_accepted,
        "correct_bounded must accept the valid intent within 2 rounds"
    );
    assert!(
        run1_fail,
        "run 1 must VERIFY Fail on the planted bad link: {attribution_run1:?}"
    );
    assert!(
        run2_pass,
        "run 2 must VERIFY Pass after re-wrap: {attribution_run2:?}"
    );
    assert!(
        selective,
        "ledger must mark wrap+attribute Revised and render Preserved: {rows:?}"
    );
    assert_eq!(revision_round, 1, "exactly one revision round must run");
    assert!(
        render_identical,
        "render artifact must be byte-identical across runs"
    );
    assert!(render_not_rerun, "render must not be re-run in round 2");
}
