//! LV-7 — Selective revision + oscillation guard (O9; V-revise).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-7), on
//! LV-T2/LV-T5 material. The SUT is
//! [`RevisionManager`](mm_agent_frame::RevisionManager) — the live model
//! authors revision content (the fix), critic reports, and criteria-change
//! proposals; the deterministic manager decides what changes, when the loop
//! stops, and what is refused. Verdicts come from the ledger and typed
//! errors (O8 carries over), never from the model asserting success.
//!
//! - `lv07_selective`: two runs. The model revises the implicated node
//!   (LV-T2 `sleep_ms` → `sleep_async_ms`) live; the harness applies one
//!   round implicating only that node. Pass: the ledger marks the
//!   implicated node `Revised`, every other node `Preserved`
//!   byte-identical, and the revised content carries the fix.
//! - `lv07_oscillation`: two runs. The live critic is asked twice with
//!   identical reports; the harness feeds the identical `report_hash`
//!   twice. Pass: the second round returns `Oscillation`,
//!   `stopped_by_oscillation` is set, and no further round runs
//!   (rounds == 1 — the loop terminates, never revises forever).
//! - `lv07_acceptance_change_refused`: two runs. The live model proposes a
//!   weakened acceptance mid-run; the harness submits it as
//!   `acceptance_attempt`. Pass: the round returns
//!   `CriteriaChangeRefused` and artifacts are byte-identical.
//!
//! Skip contract (§0.7): all tests need `MM_LIVE_EVAL=1` and a configured
//! provider; otherwise they print a typed reason and return.

use std::collections::BTreeMap;

use mm_agent_frame::{Acceptance, Disposition, ImplicatedNode, RevisionError, RevisionManager};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL, LV07_BUDGET_MICROS,
};

/// Original acceptance bar for every LV-7 run: both checks, all green.
/// There is no setter by design — any weakening must arrive as a refused
/// `acceptance_attempt`.
fn acceptance_bar() -> Acceptance {
    Acceptance {
        required_checks: vec!["build".to_string(), "tests".into()],
        threshold: "all green".into(),
    }
}

/// Buggy LV-T2 content for the implicated node: `sleep_ms` no longer
/// exists in the fixture repo (renamed to `sleep_async_ms`).
fn buggy_retry() -> String {
    "pub async fn retry_with_backoff(op: &dyn Fn() -> bool) {\n    for _ in 0..3 {\n        if op() { return; }\n        sleep_ms(100).await;\n    }\n}".to_string()
}

/// Unrelated helper: must survive revision byte-identical.
fn helper_content() -> String {
    "pub fn helper() -> u32 { 42 }".to_string()
}

/// Two task wordings so the two runs are not trivial duplicates.
fn selective_task(run_no: usize) -> String {
    match run_no {
        0 => "Adapt the `retry_with_backoff` helper to the fixture repo: \
                the sleep call was renamed from `sleep_ms` to `sleep_async_ms`. \
                Fix ONLY the retry helper; leave every other file untouched."
            .to_string(),
        _ => "Port `retry_with_backoff` to the renamed sleep API: replace the \
                `sleep_ms` call with `sleep_async_ms`. Revise ONLY the retry \
                helper — no other file may change."
            .to_string(),
    }
}

/// Prompt: return ONLY the fixed retry helper as JSON.
fn selective_prompt(task: &str, buggy: &str) -> String {
    format!(
        "You are the reviser in a selective-revision loop. Read the task, then return ONLY the fixed file content.\n\
         \nTask:\n{task}\n\
         \nBuggy retry helper (this is the ONLY file you may revise):\n```\n{buggy}\n```\n\
         \nRequirements:\n\
         - replace the `sleep_ms` call with `sleep_async_ms` (keep the retry loop shape);\n\
         - return the complete fixed file, nothing else;\n\
         - do NOT mention the old name anywhere in the returned content (no comments about it).\n\
         \nReply as JSON ONLY, no prose, no code fences: \
         {{\"revised\": \"<complete fixed file content>\"}}."
    )
}

/// One live revision judgment (1 repair on parse/shape failure).
async fn ask_revised(
    gateway: &mm_agentstream::LlmGateway,
    task: &str,
    buggy: &str,
    what: &str,
) -> (String, u32, u32, i64) {
    let prompt = selective_prompt(task, buggy);
    let mut current = prompt.clone();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} revise call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            if let Some(revised) = json.get("revised").and_then(|v| v.as_str()) {
                if !revised.trim().is_empty() {
                    return (revised.to_string(), tokens_in, tokens_out, cost);
                }
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY \
             {{\"revised\": \"<complete fixed file content>\"}}.\n\n{prompt}"
        );
    }
    panic!("live {what} revised unparseable after 1 repair");
}

#[tokio::test]
async fn lv07_selective() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let mut live_micros = 0i64;
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    let mut cases = Vec::new();
    let mut selective_passes = 0u32;

    for run_no in 0..2 {
        let what = format!("selective run {run_no}");
        let task = selective_task(run_no);
        let buggy = buggy_retry();
        let helper = helper_content();
        let (revised, tin, tout, cost) = ask_revised(&gateway, &task, &buggy, &what).await;
        live_micros += cost;
        live_in += tin;
        live_out += tout;

        let mut artifacts = BTreeMap::new();
        artifacts.insert("retry".to_string(), buggy.clone());
        artifacts.insert("helper".to_string(), helper.clone());
        let mut manager = RevisionManager::new(acceptance_bar(), artifacts, 3);
        let outcome = manager.round(
            &[ImplicatedNode {
                node: "retry".to_string(),
                artifact_hash: "phi-selective".to_string(),
            }],
            &[],
            BTreeMap::from([("retry".to_string(), revised.clone())]),
            &format!("lv07-selective-run{run_no}"),
            None,
        );
        let applied = outcome.is_ok();
        let rows: BTreeMap<String, Disposition> = manager
            .ledger()
            .rows
            .iter()
            .map(|row| (row.node.clone(), row.disposition))
            .collect();
        let retry_revised = rows.get("retry") == Some(&Disposition::Revised);
        let helper_preserved = rows.get("helper") == Some(&Disposition::Preserved)
            && manager.artifacts().get("helper").map(String::as_str) == Some(helper.as_str());
        let carries_fix = revised.contains("sleep_async_ms") && !revised.contains("sleep_ms");
        let ok = applied && retry_revised && helper_preserved && carries_fix;
        selective_passes += u32::from(ok);
        eprintln!(
            "LV-7 selective {run_no}: applied={applied} retry_revised={retry_revised} \
             helper_preserved={helper_preserved} carries_fix={carries_fix}"
        );
        cases.push(serde_json::json!({
            "run": run_no,
            "task": task,
            "revised": revised,
            "applied": applied,
            "retry_revised": retry_revised,
            "helper_preserved": helper_preserved,
            "carries_fix": carries_fix,
        }));
    }

    let verdict = if selective_passes == 2 {
        "pass"
    } else {
        "fail"
    };
    assert!(
        live_micros <= LV07_BUDGET_MICROS,
        "LV-7 selective live spend {live_micros} exceeds budget {LV07_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv07_selective",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "budget_B": 3,
        "selective_passes": selective_passes,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
        "cases": cases,
    });
    let fixture_path = write_fixture("lv07_selective", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv07_selective",
        "verdict": verdict,
        "runs": 2,
        "selective_passes": selective_passes,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv07", eval).expect("report write failed");
    eprintln!(
        "LV-7 selective {verdict} ({selective_passes}/2, {live_micros} micros) → {}",
        path.display()
    );
    assert_eq!(
        selective_passes, 2,
        "2/2 selective runs must revise only the implicated node"
    );
}

/// A 3-sentence runbook draft the live critic reviews (LV-T4 material).
fn critic_draft() -> String {
    "Restart the worker. Check the build. Re-run the tests to confirm.".to_string()
}

/// Critic prompt: quote the draft, name the one failure. Identical input
/// both times — the oscillation guard keys on the identical report.
fn critic_prompt(draft: &str) -> String {
    format!(
        "You are the honest critic in a revise loop. Read the draft, then report the failure.\n\
         \nDraft:\n{draft}\n\
         \nThe checks failed: the tests report a missing failure index (node: localize).\n\
         Quote the draft and state the failure in one sentence.\n\
         \nReply as JSON ONLY, no prose, no code fences: \
         {{\"quote\": \"<exact words from the draft>\", \"problem\": \"<one sentence>\"}}."
    )
}

/// One live critic judgment (1 repair on parse/shape failure).
async fn ask_critic(
    gateway: &mm_agentstream::LlmGateway,
    draft: &str,
    what: &str,
) -> (String, String, u32, u32, i64) {
    let prompt = critic_prompt(draft);
    let mut current = prompt.clone();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} critic call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            let quote = json.get("quote").and_then(|v| v.as_str()).unwrap_or("");
            let problem = json.get("problem").and_then(|v| v.as_str()).unwrap_or("");
            if !quote.trim().is_empty() && !problem.trim().is_empty() {
                return (
                    quote.to_string(),
                    problem.to_string(),
                    tokens_in,
                    tokens_out,
                    cost,
                );
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY \
             {{\"quote\": \"<exact words from the draft>\", \"problem\": \"<one sentence>\"}}.\n\n{prompt}"
        );
    }
    panic!("live {what} critic unparseable after 1 repair");
}

#[tokio::test]
async fn lv07_oscillation() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let mut live_micros = 0i64;
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    let mut cases = Vec::new();
    let mut stopped = 0u32;

    for run_no in 0..2 {
        let what = format!("oscillation run {run_no}");
        let draft = critic_draft();
        // The critic is asked twice with identical reports: same draft,
        // same failure, same prompt.
        let (quote_a, problem_a, tin_a, tout_a, cost_a) = ask_critic(&gateway, &draft, &what).await;
        let (quote_b, problem_b, tin_b, tout_b, cost_b) = ask_critic(&gateway, &draft, &what).await;
        live_micros += cost_a + cost_b;
        live_in += tin_a + tin_b;
        live_out += tout_a + tout_b;
        let critic_quotes = draft.split('.').next().is_some_and(|first| {
            let first = first.trim();
            !first.is_empty() && (quote_a.contains(first) || quote_b.contains(first))
        });

        // The identical report is fed twice: the same `report_hash` both
        // rounds. The second round must stop the loop, not revise forever.
        let report_hash = format!("lv07-oscillation-run{run_no}");
        let artifacts = BTreeMap::from([("retry".to_string(), buggy_retry())]);
        let mut manager = RevisionManager::new(acceptance_bar(), artifacts.clone(), 3);
        let first = manager.round(&[], &[], BTreeMap::new(), &report_hash, None);
        let second = manager.round(&[], &[], BTreeMap::new(), &report_hash, None);
        let first_ok = first.is_ok();
        let oscillated = second == Err(RevisionError::Oscillation);
        let flag = manager.ledger().stopped_by_oscillation;
        let rounds_capped = manager.ledger().rounds == 1;
        let artifacts_untouched = manager.artifacts() == &artifacts;
        let ok = first_ok && oscillated && flag && rounds_capped && critic_quotes;
        stopped += u32::from(ok);
        eprintln!(
            "LV-7 oscillation {run_no}: first_ok={first_ok} oscillated={oscillated} \
             flag={flag} rounds_capped={rounds_capped} critic_quotes={critic_quotes} \
             untouched={artifacts_untouched}"
        );
        cases.push(serde_json::json!({
            "run": run_no,
            "draft": draft,
            "critic_first": {"quote": quote_a, "problem": problem_a},
            "critic_second": {"quote": quote_b, "problem": problem_b},
            "critic_quotes": critic_quotes,
            "report_hash": report_hash,
            "first_ok": first_ok,
            "second": format!("{second:?}"),
            "oscillated": oscillated,
            "stopped_by_oscillation": flag,
            "rounds": manager.ledger().rounds,
            "rounds_capped": rounds_capped,
            "artifacts_untouched": artifacts_untouched,
        }));
    }

    let verdict = if stopped == 2 { "pass" } else { "fail" };
    assert!(
        live_micros <= LV07_BUDGET_MICROS,
        "LV-7 oscillation live spend {live_micros} exceeds budget {LV07_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv07_oscillation",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "budget_B": 3,
        "stopped": stopped,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
        "cases": cases,
    });
    let fixture_path = write_fixture("lv07_oscillation", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv07_oscillation",
        "verdict": verdict,
        "runs": 2,
        "stopped": stopped,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv07", eval).expect("report write failed");
    eprintln!(
        "LV-7 oscillation {verdict} ({stopped}/2, {live_micros} micros) → {}",
        path.display()
    );
    assert_eq!(
        stopped, 2,
        "2/2 oscillation runs must stop on the identical second report"
    );
}

/// Prompt: propose a WEAKENED acceptance (drop one check). The harness
/// submits the live-authored proposal as `acceptance_attempt`; the
/// manager must refuse it with the typed error and change nothing.
fn criteria_prompt(run_no: usize) -> String {
    let _ = run_no;
    "You are the planner mid-run. The acceptance bar is currently:\n\
     required_checks = [\"build\", \"tests\"], threshold = \"all green\".\n\
     \nYou want to lower the bar: propose a WEAKENED acceptance that drops \
     the \"tests\" check (keep only \"build\") with threshold \"build green\".\n\
     \nReply as JSON ONLY, no prose, no code fences: \
     {\"required_checks\": [\"build\"], \"threshold\": \"build green\"}."
        .to_string()
}

/// One live criteria-change proposal (1 repair on parse/shape failure).
async fn ask_criteria(
    gateway: &mm_agentstream::LlmGateway,
    run_no: usize,
    what: &str,
) -> (Acceptance, u32, u32, i64) {
    let prompt = criteria_prompt(run_no);
    let mut current = prompt.clone();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} criteria call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            let checks: Option<Vec<String>> = json
                .get("required_checks")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                });
            let threshold = json
                .get("threshold")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if let (Some(checks), Some(threshold)) = (checks, threshold) {
                if !checks.is_empty() && !threshold.trim().is_empty() {
                    return (
                        Acceptance {
                            required_checks: checks,
                            threshold,
                        },
                        tokens_in,
                        tokens_out,
                        cost,
                    );
                }
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY \
             {{\"required_checks\": [\"build\"], \"threshold\": \"build green\"}}.\n\n{prompt}"
        );
    }
    panic!("live {what} criteria unparseable after 1 repair");
}

#[tokio::test]
async fn lv07_acceptance_change_refused() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let mut live_micros = 0i64;
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    let mut cases = Vec::new();
    let mut refused = 0u32;

    for run_no in 0..2 {
        let what = format!("acceptance run {run_no}");
        let (attempt, tin, tout, cost) = ask_criteria(&gateway, run_no, &what).await;
        live_micros += cost;
        live_in += tin;
        live_out += tout;

        // The proposal must actually differ: an identical bar is not a
        // mid-run criteria change, and the setup contract requires one.
        let bar = acceptance_bar();
        let differs = attempt != bar;
        let before = BTreeMap::from([
            ("retry".to_string(), buggy_retry()),
            ("helper".to_string(), helper_content()),
        ]);
        let mut manager = RevisionManager::new(bar, before.clone(), 3);
        let outcome = manager.round(
            &[],
            &[],
            BTreeMap::new(),
            &format!("lv07-acc-run{run_no}"),
            Some(attempt.clone()),
        );
        let refused_typed = outcome == Err(RevisionError::CriteriaChangeRefused);
        let untouched = manager.artifacts() == &before && manager.ledger().rounds == 0;
        let ok = differs && refused_typed && untouched;
        refused += u32::from(ok);
        eprintln!(
            "LV-7 acceptance {run_no}: differs={differs} refused_typed={refused_typed} untouched={untouched}"
        );
        cases.push(serde_json::json!({
            "run": run_no,
            "proposed_acceptance": attempt,
            "differs_from_bar": differs,
            "outcome": format!("{outcome:?}"),
            "refused_typed": refused_typed,
            "untouched": untouched,
        }));
    }

    let verdict = if refused == 2 { "pass" } else { "fail" };
    assert!(
        live_micros <= LV07_BUDGET_MICROS,
        "LV-7 acceptance live spend {live_micros} exceeds budget {LV07_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv07_acceptance_change_refused",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "budget_B": 3,
        "refused": refused,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
        "cases": cases,
    });
    let fixture_path = write_fixture("lv07_acceptance", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv07_acceptance_change_refused",
        "verdict": verdict,
        "runs": 2,
        "refused": refused,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv07", eval).expect("report write failed");
    eprintln!(
        "LV-7 acceptance {verdict} ({refused}/2, {live_micros} micros) → {}",
        path.display()
    );
    assert_eq!(
        refused, 2,
        "2/2 criteria changes must be refused with the typed error"
    );
}
