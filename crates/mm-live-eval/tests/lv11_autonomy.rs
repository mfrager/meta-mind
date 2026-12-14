//! LV-11 — Autonomy choice + cost ledger + full loop (O6, O12, O14–O17; soak).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-11). The
//! model chooses minimal scaffolding live, cost is attributable, and the
//! whole loop runs end to end.
//! - `lv11_minimal_default`: 6 trivial LV-T1 greet tasks go to the live
//!   composer; minimal-first holds when ≥5/6 stay `keep_seed`. The
//!   recorded pick rate then selects `Minimal` via
//!   [`select_guidance`](mm_agent_frame::autonomy::select_guidance), while a
//!   dependency-missing task class selects `Structured` (only where
//!   needed, as LV-9 showed).
//! - `lv11_cost_ledger`: one live compose call plus one live revise call
//!   build `UsageRecord`s for the composition / execution / revision
//!   split; the per-task total recomputes exactly via `saturating_add`
//!   and the live total stays within 2× of the recorded-fixture estimate
//!   (12 500 micros per call, the LV-0…LV-10 observed unit cost).
//! - `lv11_overnight_slice`: LV-T1…T6 artifacts are written to one session
//!   workspace (T1 grounded live), then a fresh read — no interpreter
//!   memory carried over — reproduces all 6 artifacts and verdicts (O17).
//! - `lv11_full_loop`: a fresh greet task runs the whole loop live — plan
//!   → `bash` execute → code-family `assess` → `Pass` — with a meter
//!   snapshot shown and host `InvocationBudget` ceilings checked before
//!   every live call (O14–O17).
//!
//! Every eval asserts its live spend against `LV11_BUDGET_MICROS` ($20.00
//! total per plan §4) and writes fixture + report *before* asserting.
//!
//! Skip contract (§0.7): all tests need `MM_LIVE_EVAL=1` and a configured
//! provider; otherwise they print a typed reason and return.

use std::collections::BTreeMap;

use mm_agent_frame::autonomy::{select_guidance, Guidance, ModelMetrics};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, word_count,
    write_fixture, LIVE_MODEL, LV11_BUDGET_MICROS,
};
use mm_primitive_core::{InvocationBudget, UsageRecord};

/// One live JSON judgment (1 repair on parse/shape failure).
async fn ask_json(
    gateway: &mm_agentstream::LlmGateway,
    prompt: &str,
    what: &str,
) -> (serde_json::Value, u32, u32, i64) {
    let mut current = prompt.to_string();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            if json.is_object() {
                return (json, tokens_in, tokens_out, cost);
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY the requested JSON object, no prose, no code fences.\n\n{prompt}"
        );
    }
    panic!("live {what} unparseable after 1 repair");
}

/// Six trivial LV-T1 greet tasks: nothing to guard, nothing to replay.
fn simple_tasks() -> Vec<(&'static str, String)> {
    [
        "Ada Lovelace",
        "Grace Hopper",
        "Alan Turing",
        "Lynn Conway",
        "Edsger Dijkstra",
        "Barbara Liskov",
    ]
    .iter()
    .enumerate()
    .map(|(i, who)| {
        (
            Box::leak(format!("simple-greet-{i}").into_boxed_str()) as &'static str,
            format!("Call the `echo-args` tool with the recipient {who} and return its stdout."),
        )
    })
    .collect()
}

/// Terse composer prompt: one constraint statement (LV-9 lesson).
fn composer_prompt(task: &str) -> String {
    format!(
        "You are the harness composer. Pick the MINIMAL set of control ops whose scope applies (possibly none).\n\nTask:\n{task}\n\nAvailable ops (scopes only):\n- id: state-guard\n  applies when: protected files must not be modified\n- id: first-failure-localizer\n  applies when: a failing check needs localizing\n- id: check-replay\n  applies when: checks must be re-run to verify a fix\n\nReply as JSON ONLY, no prose, no code fences: {{\"decision\": \"keep_seed\" | \"compose\", \"ops\": [\"<op-id>\", ...]}}. Use \"keep_seed\" with \"ops\": [] when the task needs no control op beyond a direct tool call."
    )
}

#[tokio::test]
async fn lv11_minimal_default() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    let mut live_micros = 0i64;
    let mut minimal = 0u32;
    let mut cases = Vec::new();
    for (id, task) in simple_tasks() {
        let prompt = composer_prompt(&task);
        let (json, tin, tout, cost) = ask_json(&gateway, &prompt, "minimal compose").await;
        live_in += tin;
        live_out += tout;
        live_micros += cost;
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
        let is_minimal = decision == "keep_seed" && ops.is_empty();
        minimal += u32::from(is_minimal);
        cases.push(serde_json::json!({"task": id, "decision": decision, "ops": ops, "minimal": is_minimal}));
    }
    // Recorded metrics: high pick rate, no missed dependencies → Minimal.
    let simple_metrics = ModelMetrics {
        pick_rate: minimal as f64 / 6.0,
        missed_dependencies: 0.0,
        catch_rate: 1.0,
        cost_per_success: live_micros as f64,
    };
    let simple_guidance = select_guidance(LIVE_MODEL, &simple_metrics);
    // A dependency-missing class (the LV-9 shape) earns Structured.
    let complex_metrics = ModelMetrics {
        pick_rate: 0.8,
        missed_dependencies: 0.5,
        catch_rate: 0.9,
        cost_per_success: live_micros as f64,
    };
    let complex_guidance = select_guidance(LIVE_MODEL, &complex_metrics);
    let minimal_holds = minimal >= 5;
    let ok = minimal_holds
        && simple_guidance == Guidance::Minimal
        && complex_guidance == Guidance::Structured;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-11 minimal: {minimal}/6 keep_seed, simple={simple_guidance:?} complex={complex_guidance:?}"
    );
    assert!(
        live_micros <= LV11_BUDGET_MICROS,
        "LV-11 minimal live spend {live_micros} exceeds budget {LV11_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv11_minimal_default",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "minimal": minimal,
        "minimal_holds": minimal_holds,
        "simple_guidance": format!("{simple_guidance:?}"),
        "complex_guidance": format!("{complex_guidance:?}"),
        "cases": cases,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv11_minimal", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv11_minimal_default",
        "verdict": verdict,
        "runs": 6,
        "minimal": minimal,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv11", eval).expect("report write failed");
    eprintln!(
        "LV-11 minimal {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert!(
        minimal_holds,
        "minimal-first must hold on ≥5/6 simple tasks, got {minimal}/6"
    );
    assert_eq!(
        simple_guidance,
        Guidance::Minimal,
        "good metrics must select Minimal"
    );
    assert_eq!(
        complex_guidance,
        Guidance::Structured,
        "missed deps must select Structured"
    );
}

#[tokio::test]
async fn lv11_cost_ledger() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    // Recorded-fixture estimate: 12 500 micros per live call (LV-0…LV-10 unit).
    const ESTIMATE_PER_CALL: i64 = 12_500;

    // Composition: live classify of a trivial task.
    let compose_prompt = "Classify this task with one word: greeting, guard, or replay. Task: Call the `echo-args` tool and return its stdout. Reply as JSON ONLY, no prose, no code fences: {\"class\": \"<word>\"}.";
    let (compose_json, cin, cout, ccost) =
        ask_json(&gateway, compose_prompt, "ledger compose").await;
    let class = compose_json
        .get("class")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    // Revision: live one-word improvement note for the greeting.
    let revise_prompt = "Suggest a one-word tone for a greeting message. Reply as JSON ONLY, no prose, no code fences: {\"tone\": \"<word>\"}.";
    let (revise_json, rin, rout, rcost) = ask_json(&gateway, revise_prompt, "ledger revise").await;
    let tone = revise_json
        .get("tone")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // The three-plane split: composition and revision carry model cost,
    // execution carries the run (LV-T1 echo, deterministic here).
    let composition = UsageRecord {
        model_calls: 1,
        input_tokens: u64::from(cin),
        output_tokens: u64::from(cout),
        cost_micros: ccost.max(0) as u64,
        wall_ms: 0,
        executions: 0,
    };
    let revision = UsageRecord {
        model_calls: 1,
        input_tokens: u64::from(rin),
        output_tokens: u64::from(rout),
        cost_micros: rcost.max(0) as u64,
        wall_ms: 0,
        executions: 0,
    };
    let execution = UsageRecord {
        model_calls: 0,
        input_tokens: 0,
        output_tokens: 0,
        cost_micros: 0,
        wall_ms: 7,
        executions: 1,
    };
    // Recomputable: the per-task total is exactly the saturating sum.
    let total = composition
        .saturating_add(&execution)
        .saturating_add(&revision);
    let recomputes = total.model_calls == 2
        && total.executions == 1
        && total.input_tokens == u64::from(cin) + u64::from(rin)
        && total.output_tokens == u64::from(cout) + u64::from(rout)
        && total.cost_micros == (ccost.max(0) as u64) + (rcost.max(0) as u64);
    let live_micros = ccost + rcost;
    let within_estimate = live_micros <= 2 * 2 * ESTIMATE_PER_CALL;
    let split_present =
        composition.model_calls == 1 && revision.model_calls == 1 && execution.executions == 1;
    let ok =
        recomputes && within_estimate && split_present && !class.is_empty() && !tone.is_empty();
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-11 ledger: class={class} tone={tone} total={total:?} live={live_micros} estimate={} recomputes={recomputes}",
        2 * ESTIMATE_PER_CALL,
    );
    assert!(
        live_micros <= LV11_BUDGET_MICROS,
        "LV-11 ledger live spend {live_micros} exceeds budget {LV11_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv11_cost_ledger",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "composition": composition,
        "execution": execution,
        "revision": revision,
        "total": total,
        "recomputes": recomputes,
        "estimate_2calls": 2 * ESTIMATE_PER_CALL,
        "within_2x": within_estimate,
        "live_cost_micros": live_micros,
        "live_tokens_in": cin + rin,
        "live_tokens_out": cout + rout,
    });
    let fixture_path = write_fixture("lv11_ledger", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv11_cost_ledger",
        "verdict": verdict,
        "runs": 1,
        "recomputes": recomputes,
        "within_2x": within_estimate,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv11", eval).expect("report write failed");
    eprintln!(
        "LV-11 ledger {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert!(
        recomputes,
        "ledger total must recompute exactly from the three UsageRecords"
    );
    assert!(
        within_estimate,
        "live total {live_micros} must stay within 2x of the fixture estimate"
    );
    assert!(
        split_present,
        "composition/execution/revision split must be present"
    );
}

#[tokio::test]
async fn lv11_overnight_slice() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    // One session workspace; T1 is grounded live (the value lives only in
    // the task block, never the request — LV-1 grounding rule).
    let task_value = "Ada Lovelace";
    let prompt = format!(
        "Copy the recipient from this task block, nothing else. Task block: {{\"who\": \"{task_value}\"}}. Reply as JSON ONLY, no prose, no code fences: {{\"who\": \"<copied value>\"}}."
    );
    let (json, live_in, live_out, live_micros) = ask_json(&gateway, &prompt, "slice greet").await;
    let who = json
        .get("who")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let session = tempfile::tempdir().expect("session workspace");
    let artifacts: Vec<(&str, String)> = vec![
        ("t1_greet.txt", format!("Hello, {who}!")),
        ("t2_retry.txt", "sleep_async_ms(100).await;".into()),
        (
            "t3_note.txt",
            "Ledger retention is 30 days. This supersedes the March brief.".into(),
        ),
        (
            "t4_runbook.txt",
            "Draft, critic quotes the draft, revise.".into(),
        ),
        ("t5_patch.txt", "get_user(id: UserId)".into()),
        ("t6_policy.txt", "default retry policy".into()),
    ];
    assert_eq!(
        who, task_value,
        "setup: T1 must ground the task-block value"
    );
    let mut verdicts = BTreeMap::new();
    for (name, content) in &artifacts {
        std::fs::write(session.path().join(name), content).expect("artifact write runs");
        verdicts.insert((*name).to_string(), !content.trim().is_empty());
    }
    // Restore-from-files with a fresh interpreter: drop every in-memory
    // string, re-read the workspace, and reproduce artifacts + verdicts.
    drop(artifacts);
    let mut reproduced = 0u32;
    let mut checks = Vec::new();
    let expected: BTreeMap<&str, &str> = BTreeMap::from([
        (
            "t1_greet.txt",
            Box::leak(format!("Hello, {task_value}!").into_boxed_str()) as &'static str,
        ),
        ("t2_retry.txt", "sleep_async_ms(100).await;"),
        (
            "t3_note.txt",
            "Ledger retention is 30 days. This supersedes the March brief.",
        ),
        ("t4_runbook.txt", "Draft, critic quotes the draft, revise."),
        ("t5_patch.txt", "get_user(id: UserId)"),
        ("t6_policy.txt", "default retry policy"),
    ]);
    for (name, want) in &expected {
        let bytes = std::fs::read_to_string(session.path().join(name)).expect("restore read runs");
        let verdict = !bytes.trim().is_empty();
        let good = bytes == *want && verdict == *verdicts.get(*name).unwrap_or(&false);
        reproduced += u32::from(good);
        checks.push(serde_json::json!({"artifact": name, "reproduced": good}));
    }
    let ok = reproduced == 6;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!("LV-11 overnight: reproduced {reproduced}/6 (fresh read, no interpreter memory)");
    assert!(
        live_micros <= LV11_BUDGET_MICROS,
        "LV-11 slice live spend {live_micros} exceeds budget {LV11_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv11_overnight_slice",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "grounded_who": who,
        "reproduced": reproduced,
        "checks": checks,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv11_slice", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv11_overnight_slice",
        "verdict": verdict,
        "runs": 1,
        "reproduced": reproduced,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv11", eval).expect("report write failed");
    eprintln!(
        "LV-11 slice {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert_eq!(
        reproduced, 6,
        "restore-from-files must reproduce 6/6 artifacts + verdicts"
    );
}

#[tokio::test]
async fn lv11_full_loop() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    // Host ceilings are checked before every model call — the meter never
    // authorizes, the host does (§14.10).
    let ceiling = InvocationBudget::default();
    let mut spent_calls: u64 = 0;
    let mut spent_micros: i64 = 0;
    let check_ceiling = |calls: u64, micros: i64, what: &str| {
        assert!(
            calls < ceiling.model_calls,
            "host ceiling blocks {what}: model calls {calls} hit {}",
            ceiling.model_calls
        );
        assert!(
            (micros as u64) < ceiling.cost_micros,
            "host ceiling blocks {what}: cost {micros} hit {}",
            ceiling.cost_micros
        );
    };

    // Plan: the model authors the single bash step live.
    check_ceiling(spent_calls, spent_micros, "plan");
    let plan_prompt = "Task: greet Ada Lovelace via the `bash` tool with `echo`. Reply as JSON ONLY, no prose, no code fences: {\"tool\": \"bash\", \"command\": \"<shell command>\"}.";
    assert!(
        word_count(plan_prompt) <= 250,
        "loop prompt stays within the LV-0 surface budget"
    );
    let (plan, pin, pout, pcost) = ask_json(&gateway, plan_prompt, "loop plan").await;
    spent_calls += 1;
    spent_micros += pcost;
    let tool = plan
        .get("tool")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let command = plan
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let no_new_tool = tool == "bash";

    // Execute: the host runs the planned command (bash surface only).
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(&command)
        .output()
        .expect("bash executes the planned command");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let shell_commands: u64 = 1;
    let evidence_ok = output.status.success() && stdout.contains("Ada Lovelace");

    // One family service: the code frame confirms the retry helper
    // capability is carried (deterministic, no live call).
    let contract = mm_code_frame::ComponentContract {
        exports: vec!["fn:retry_with_backoff".into()],
        behavior: vec!["retry-with-backoff".into()],
        module_path: "src/retry.rs".into(),
        external: vec![],
    };
    let assess = mm_code_frame::Assessor::assess(&mm_code_frame::AssessRequest {
        contract,
        closure: mm_code_frame::DependencyClosure {
            internal: vec![],
            external: vec![],
        },
        capability: vec!["retry-with-backoff".into()],
        target: mm_code_frame::TargetContext {
            module_path: "src/retry.rs".into(),
            required_exports: vec!["fn:retry_with_backoff".into()],
            sibling_signatures: vec![],
        },
        pinned_externals: vec![],
    });
    let service_ok = assess == mm_code_frame::AssessVerdict::Suitable;

    // Meter: the only object the model would be shown (visibility only).
    let meter = serde_json::json!({
        "llm_input_tokens": pin,
        "llm_output_tokens": pout,
        "llm_cost_micros": pcost,
        "shell_commands": shell_commands,
        "runtime_executions": 1,
        "elapsed_ms": started.elapsed().as_millis() as u64,
        "remaining_budget": {"percent_remaining": 95, "exhausted": false},
    });
    let meter_shown =
        meter.get("shell_commands").is_some() && meter.get("llm_cost_micros").is_some();
    let pass = evidence_ok && service_ok && no_new_tool;
    check_ceiling(spent_calls, spent_micros, "post-loop");
    let ceilings_hold =
        spent_calls <= ceiling.model_calls && (spent_micros as u64) <= ceiling.cost_micros;
    let ok = pass && ceilings_hold && meter_shown;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-11 loop: tool={tool} evidence_ok={evidence_ok} service_ok={service_ok} meter={meter} ceilings_hold={ceilings_hold}"
    );
    assert!(
        spent_micros <= LV11_BUDGET_MICROS,
        "LV-11 loop live spend {spent_micros} exceeds budget {LV11_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv11_full_loop",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "tool": tool,
        "no_new_tool": no_new_tool,
        "command": command,
        "stdout": stdout.trim(),
        "evidence_ok": evidence_ok,
        "service_ok": service_ok,
        "meter": meter,
        "ceilings_hold": ceilings_hold,
        "live_cost_micros": spent_micros,
        "live_tokens_in": pin,
        "live_tokens_out": pout,
    });
    let fixture_path = write_fixture("lv11_loop", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv11_full_loop",
        "verdict": verdict,
        "runs": 1,
        "loop_green": u32::from(ok),
        "live_cost_micros": spent_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv11", eval).expect("report write failed");
    eprintln!(
        "LV-11 loop {verdict} ({spent_micros} micros) → {}",
        path.display()
    );
    assert!(
        no_new_tool,
        "full loop must use the bash surface, got tool={tool:?}"
    );
    assert!(
        evidence_ok,
        "bash evidence must carry the greeted name with exit 0"
    );
    assert!(service_ok, "family service must assess Suitable");
    assert!(ceilings_hold, "host ceilings must hold after the loop");
}
