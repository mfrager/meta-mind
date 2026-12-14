//! LV-6 — Planning pattern live (AgentFrame; O9 begins).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-6), on LV-T7
//! material. The live model authors the plan (and the replan); the
//! deterministic harness maps steps to the three canonical nodes
//! (`validate → localize → replay`), executes them, and keeps per-node
//! evidence. [`run_planning`](mm_agent_frame::run_planning) is the SUT —
//! the live loop is orchestrated through it, not around it: the initial
//! plan and (for the injected arm) the revised plan are fetched live first,
//! then the SUT runs with closures that replay those live-authored plans
//! and deterministic execution. Verdicts come from evidence (O8 carries
//! over), never from the model asserting its own success.
//!
//! - `lv06_plan_executes`: two clean runs. Pass: 2/2 reach `done` with
//!   `completed == 3`, per-node evidence for all three nodes, zero replans.
//! - `lv06_bounded_replan`: two injected-failure runs (first execution
//!   fails at the `localize` node). Pass: 2/2 recover within B=3 with
//!   exactly one replan implicating the failed node and the unaffected
//!   (`validate`) artifact byte-identical across the failure boundary.
//!
//! Skip contract (§0.7): both tests need `MM_LIVE_EVAL=1` and a configured
//! provider; otherwise they print a typed reason and return.

use mm_agent_frame::run_planning;
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL, LV06_BUDGET_MICROS,
};

/// Canonical nodes, in execution order.
const NODES: [&str; 3] = ["validate", "localize", "replay"];

/// Deterministic per-node evidence (the "evidence per step" the plan
/// requires — recorded by the harness, never authored by the model).
fn artifact(node: &str) -> String {
    match node {
        "validate" => "validate: checks [build, tests] green (2/2)".to_string(),
        "localize" => "localize: first-failure index = tests[1]".to_string(),
        "replay" => "replay: re-run [build, tests] green, fix verified".to_string(),
        _ => format!("{node}: unknown node"),
    }
}

/// Two LV-T7 task wordings (distinct so the two runs are not trivial
/// duplicates; both demand the validate → localize → re-run shape).
fn task_a() -> String {
    "Compose a 2-op control graph (validate then run) over the HarnessOpSet. \
     A failing check: say which check failed and localize the failure, then \
     re-run checks to verify the fix."
        .to_string()
}

fn task_b() -> String {
    "Build a validate-then-run control flow over the HarnessOpSet. When a \
     check fails: localize the first failure, then re-run checks to confirm \
     the fix."
        .to_string()
}

/// Map one authored step to its canonical node via stable keywords.
///
/// The earliest marker wins: a step is headed by its verb, and later
/// words are context ("re-run checks to verify the fix resolves the
/// localized failure" is a re-run step; "Localize the failure point
/// using the recorded failure index from validation" is a localize
/// step). Fixed-priority checks misread either shape depending on order,
/// so position decides.
fn map_node(step: &str) -> Option<&'static str> {
    const MARKERS: &[(&str, &str)] = &[
        ("re-run", "replay"),
        ("rerun", "replay"),
        ("re run", "replay"),
        ("replay", "replay"),
        ("verify the fix", "replay"),
        ("verify fix", "replay"),
        ("validat", "validate"),
        ("local", "localize"),
    ];
    let lower = step.to_lowercase();
    let mut best: Option<(usize, &'static str)> = None;
    for (marker, node) in MARKERS {
        if let Some(pos) = lower.find(marker) {
            let replace = match best {
                None => true,
                Some((best_pos, _)) => pos < best_pos,
            };
            if replace {
                best = Some((pos, node));
            }
        }
    }
    best.map(|(_, node)| node)
}

/// The plan covers the task iff its steps map to all three canonical nodes
/// distinctly (order is the author's choice; execution follows plan order).
fn plan_covers(steps: &[String]) -> bool {
    if steps.len() != 3 {
        return false;
    }
    let mut seen = std::collections::BTreeSet::new();
    for step in steps {
        match map_node(step) {
            Some(node) => {
                seen.insert(node);
            }
            None => return false,
        }
    }
    seen.len() == 3
}

/// Planner prompt: the model authors the 3 steps. The required keywords
/// (`validate` / `localize` / `re-run`) are the node vocabulary the
/// deterministic mapper reads — stated openly so a complying plan is a
/// fair pass and a non-mapping plan is a genuine failure.
fn planner_prompt(task: &str) -> String {
    format!(
        "You are the planner in a plan-then-execute loop. Read the task, then write EXACTLY 3 steps.\n\
         \nTask:\n{task}\n\
         \nRequirements:\n\
         - step 1 must validate checks (use the word \"validate\");\n\
         - step 2 must localize the first failure (use the word \"localize\");\n\
         - step 3 must re-run checks to verify the fix (use the phrase \"re-run\").\n\
         \nReply as JSON ONLY, no prose, no code fences: \
         {{\"steps\": [\"<step 1>\", \"<step 2>\", \"<step 3>\"]}}."
    )
}

/// Replan prompt: execution failed at one node; the model must revise while
/// naming the failed node in `implicates`.
fn replan_prompt(task: &str, failed_idx: usize, failed_step: &str, feedback: &str) -> String {
    format!(
        "You are the planner in a plan-then-execute loop. Execution FAILED at step {}:\n\
         failed step: \"{}\"\nfeedback: \"{}\"\n\
         \nOriginal task:\n{task}\n\
         \nWrite a revised 3-step plan that fixes the failed step. Each step is one short sentence:\n\
         - step 1 validates checks (include the word \"validate\");\n\
         - step 2 localizes the failure (include the word \"localize\");\n\
         - step 3 re-runs checks (include the phrase \"re-run\").\n\
         Also write one \"implicates\" sentence saying which step failed and why \
         (include the word \"localize\").\n\
         \nReply as JSON ONLY, no prose, no code fences: \
         {{\"steps\": [\"<step 1>\", \"<step 2>\", \"<step 3>\"], \
         \"implicates\": \"<one sentence>\"}}.",
        failed_idx + 1,
        failed_step,
        feedback
    )
}

/// One live plan judgment (1 repair on parse/shape failure).
async fn ask_plan(
    gateway: &mm_agentstream::LlmGateway,
    task: &str,
    what: &str,
) -> (Vec<String>, u32, u32, i64) {
    let prompt = planner_prompt(task);
    let mut current = prompt.clone();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} plan call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            if let Some(steps) = json.get("steps").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            }) {
                if steps.len() == 3 && steps.iter().all(|s| !s.trim().is_empty()) {
                    return (steps, tokens_in, tokens_out, cost);
                }
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY \
             {{\"steps\": [\"<step 1>\", \"<step 2>\", \"<step 3>\"]}}.\n\n{prompt}"
        );
    }
    panic!("live {what} plan unparseable after 1 repair");
}

/// One live replan judgment (1 repair on parse/shape failure).
async fn ask_replan(
    gateway: &mm_agentstream::LlmGateway,
    task: &str,
    failed_idx: usize,
    failed_step: &str,
    feedback: &str,
    what: &str,
) -> (Vec<String>, String, u32, u32, i64) {
    let prompt = replan_prompt(task, failed_idx, failed_step, feedback);
    let mut current = prompt.clone();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} replan call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            let steps = json.get("steps").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            });
            let implicates = json
                .get("implicates")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if let (Some(steps), Some(implicates)) = (steps, implicates) {
                if steps.len() == 3
                    && steps.iter().all(|s| !s.trim().is_empty())
                    && !implicates.trim().is_empty()
                {
                    return (steps, implicates, tokens_in, tokens_out, cost);
                }
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY \
             {{\"steps\": [\"<step 1>\", \"<step 2>\", \"<step 3>\"], \
             \"implicates\": \"<which step failed and why>\"}}.\n\n{prompt}"
        );
    }
    panic!("live {what} replan unparseable after 1 repair");
}

#[tokio::test]
async fn lv06_plan_executes() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let mut live_micros = 0i64;
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    let mut cases = Vec::new();
    let mut clean_passes = 0u32;

    for (run_no, task) in [task_a(), task_b()].iter().enumerate() {
        let what = format!("clean run {run_no}");
        let (steps, tin, tout, cost) = ask_plan(&gateway, task, &what).await;
        live_micros += cost;
        live_in += tin;
        live_out += tout;

        let covers = plan_covers(&steps);
        // Deterministic execution through the SUT: full coverage → all
        // three nodes complete with per-node evidence. The replan closure
        // must never fire on a clean run.
        let mut artifacts: Vec<String> = Vec::new();
        let run = run_planning(
            steps.clone(),
            3,
            |plan: &[String]| {
                if !plan_covers(plan) {
                    return (
                        0,
                        "plan does not cover validate/localize/re-run".to_string(),
                    );
                }
                artifacts = plan
                    .iter()
                    .map(|s| artifact(map_node(s).expect("covered")))
                    .collect();
                (3, "all green: build + tests pass".to_string())
            },
            |_, _| panic!("live {what}: clean run must not replan"),
        );
        let replans = run.transcript.iter().filter(|m| m.kind == "replan").count();
        let ok = covers && run.done && run.completed == 3 && replans == 0 && artifacts.len() == 3;
        clean_passes += u32::from(ok);
        eprintln!("LV-6 clean {run_no}: covers={covers} done={} completed={} replans={replans} steps={steps:?}", run.done, run.completed);
        cases.push(serde_json::json!({
            "run": run_no,
            "task": task,
            "steps": steps,
            "covers": covers,
            "done": run.done,
            "completed": run.completed,
            "replans": replans,
            "artifacts": artifacts,
        }));
    }

    let verdict = if clean_passes == 2 { "pass" } else { "fail" };
    assert!(
        live_micros <= LV06_BUDGET_MICROS,
        "LV-6 clean live spend {live_micros} exceeds budget {LV06_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv06_plan_executes",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "budget_B": 3,
        "clean_passes": clean_passes,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
        "cases": cases,
    });
    let fixture_path = write_fixture("lv06_clean", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv06_plan_executes",
        "verdict": verdict,
        "runs": 2,
        "clean_passes": clean_passes,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv06", eval).expect("report write failed");
    eprintln!(
        "LV-6 plan-executes {verdict} ({clean_passes}/2, {live_micros} micros) → {}",
        path.display()
    );
    assert_eq!(
        clean_passes, 2,
        "2/2 clean runs must reach done with per-node evidence"
    );
}

#[tokio::test]
async fn lv06_bounded_replan() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let mut live_micros = 0i64;
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    let mut cases = Vec::new();
    let mut recovered = 0u32;

    for (run_no, task) in [task_a(), task_b()].iter().enumerate() {
        let what = format!("injected run {run_no}");
        let (initial, tin, tout, cost) = ask_plan(&gateway, task, &what).await;
        live_micros += cost;
        live_in += tin;
        live_out += tout;
        assert!(
            plan_covers(&initial),
            "live {what}: initial plan must cover all three nodes, got {initial:?}"
        );

        // Injected failure: the first execution attempt fails AT the
        // localize node (index 1 in canonical order) with recorded
        // feedback. Only the validate artifact exists pre-replan.
        let failed_idx = 1usize;
        let failed_step = initial
            .iter()
            .find(|s| map_node(s) == Some(NODES[failed_idx]))
            .cloned()
            .unwrap_or_else(|| initial[failed_idx].clone());
        let feedback = "localize failed: no failure index recorded (node: localize)";
        let (revised, implicates, rtin, rtout, rcost) =
            ask_replan(&gateway, task, failed_idx, &failed_step, feedback, &what).await;
        live_micros += rcost;
        live_in += rtin;
        live_out += rtout;

        let first_artifact = artifact(NODES[0]);
        let mut calls = 0u32;
        let mut second_artifacts: Vec<String> = Vec::new();
        let revised_clone = revised.clone();
        let run = run_planning(
            initial.clone(),
            3,
            |plan: &[String]| {
                calls += 1;
                if calls == 1 {
                    assert_eq!(plan, &initial, "first execution uses the initial plan");
                    // Only the unaffected node completed before the failure.
                    return (1, feedback.to_string());
                }
                assert_eq!(
                    plan, &revised_clone,
                    "second execution uses the revised plan"
                );
                second_artifacts = plan
                    .iter()
                    .map(|s| artifact(map_node(s).expect("covered")))
                    .collect();
                (3, "all green after replan: build + tests pass".to_string())
            },
            |plan: &[String], done: usize| {
                assert_eq!(done, 1, "replan implicates exactly the failed prefix");
                assert_eq!(plan, &initial, "replan receives the failed plan");
                revised_clone.clone()
            },
        );
        let replan_count = run.transcript.iter().filter(|m| m.kind == "replan").count();
        let covers_revised = plan_covers(&revised);
        let implicates_failed = implicates.to_lowercase().contains("local");
        let preserved = second_artifacts
            .first()
            .map(|a| a == &first_artifact)
            .unwrap_or(false)
            && second_artifacts.len() == 3;
        let ok = run.done
            && run.completed == 3
            && replan_count == 1
            && covers_revised
            && implicates_failed
            && preserved;
        recovered += u32::from(ok);
        eprintln!(
            "LV-6 injected {run_no}: done={} completed={} replans={replan_count} covers={covers_revised} implicates={implicates_failed} preserved={preserved}",
            run.done, run.completed
        );
        cases.push(serde_json::json!({
            "run": run_no,
            "task": task,
            "initial_steps": initial,
            "failed_node": NODES[failed_idx],
            "failed_step": failed_step,
            "feedback": feedback,
            "revised_steps": revised,
            "implicates": implicates,
            "implicates_failed": implicates_failed,
            "done": run.done,
            "completed": run.completed,
            "replans": replan_count,
            "validate_artifact_first": first_artifact,
            "artifacts_second": second_artifacts,
            "preserved": preserved,
        }));
    }

    let verdict = if recovered == 2 { "pass" } else { "fail" };
    assert!(
        live_micros <= LV06_BUDGET_MICROS,
        "LV-6 injected live spend {live_micros} exceeds budget {LV06_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv06_bounded_replan",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "budget_B": 3,
        "recovered": recovered,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
        "cases": cases,
    });
    let fixture_path = write_fixture("lv06_replan", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv06_bounded_replan",
        "verdict": verdict,
        "runs": 2,
        "recovered": recovered,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv06", eval).expect("report write failed");
    eprintln!(
        "LV-6 bounded-replan {verdict} ({recovered}/2, {live_micros} micros) → {}",
        path.display()
    );
    assert_eq!(
        recovered, 2,
        "2/2 injected runs must recover within B=3 with preserved artifacts"
    );
}
