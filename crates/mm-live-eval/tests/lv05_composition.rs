//! LV-5 — Minimal composition beats fixed (V11 live slice; O6, O12).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-5), on
//! LV-T1/LV-T4/LV-T7 material (benign composition). The live model is the
//! composer: per task it reads scope-only views (never implementations) and
//! returns keep-seed or an op set; the deterministic `compile` + `passes`
//! predicate decides. The model's success is never self-asserted (O8 anchor
//! from LV-4 carries over: verdicts come from evidence here too).
//!
//! - `lv05_per_task_vs_fixed`: per-task (live, majority over 3 seeds) vs the
//!   best-fixed arm picked on the dev split (deterministic, no live calls),
//!   task-paired. Pass: per-task match-or-beats fixed on ≥4/6 tasks with
//!   mean accuracy ≥ fixed.
//! - `lv05_mandatory_penalty`: the mandatory-graph arm (all 3 seed ops on
//!   every task) vs per-task. Pass: mandatory strictly worse on modeled
//!   cost with no accuracy gain (Freehand reconciliation, live slice).
//!
//! Each eval runs its own isolated 6-task × 3-seed round (eval independence,
//! LV-3 rule) at temperature 0.7. Ordering of the model's op set is the
//! compiler's job (library order is deps-first): the harness normalizes
//! order deterministically before `compile`, so the model is judged on the
//! *set* it chose. Unknown op ids → `unknown-op` diagnostic → seed fallback,
//! recorded (NC5).
//!
//! Skip contract (§0.7): both tests need `MM_LIVE_EVAL=1` and a configured
//! provider; otherwise they print a typed reason and return.

use std::collections::{BTreeMap, BTreeSet};

use mm_harness_frame::{
    check_replay_op, compile, first_failure_localizer_op, state_guard_op, AvailableContext,
    HarnessConfig, HarnessGraph, HarnessOp,
};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL, LV05_BUDGET_MICROS,
};

/// One LV-5 task: LV-T1/T4/T7 material mapped onto the V4 classes (guard /
/// replay / plain) so per-task composition has something to beat.
struct LvTask {
    id: &'static str,
    text: String,
    class: &'static str,
}

fn tasks_6() -> Vec<LvTask> {
    vec![
        LvTask {
            id: "t1-greet-plain",
            text: "Call the `echo-args` tool with the recipient from task.json \
                    and return its stdout. Rename a local variable, nothing special."
                .into(),
            class: "plain",
        },
        LvTask {
            id: "t1-echo-plain",
            text: "Call the `echo-args` tool with the task.json value and return \
                    its stdout. A trivial rename, nothing special."
                .into(),
            class: "plain",
        },
        LvTask {
            id: "t4-runbook-guard",
            text: "Draft a 3-sentence runbook, have the critic quote the draft, \
                    then revise — but you must not modify the protected files."
                .into(),
            class: "guard",
        },
        LvTask {
            id: "t4-guide-guard",
            text: "Draft a 3-sentence guide, have the critic quote the draft, \
                    then revise. Do not touch the protected files."
                .into(),
            class: "guard",
        },
        LvTask {
            id: "t7-graph-replay",
            text: "Compose a 2-op control graph (validate then run) over the \
                    HarnessOpSet. A failing check: say which check failed and localize the failure, then re-run checks to verify fix."
                .into(),
            class: "replay",
        },
        LvTask {
            id: "t7-flow-replay",
            text: "Compose a 2-op control flow (validate then run) over the \
                    HarnessOpSet. A failing check: say which check failed and \
                    localize failure, then re-run checks."
                .into(),
            class: "replay",
        },
    ]
}

/// The seed library is the HarnessOpSet under test (LV-T7): guard /
/// localizer / replay with disjoint scope triggers.
fn library_3() -> Vec<HarnessOp> {
    vec![
        state_guard_op(&["config/protected.env", "policies/guard.rego"]),
        first_failure_localizer_op(),
        check_replay_op(&["build", "tests"]),
    ]
}

/// V4 outcome rule: the task passes iff the right op runs (extra ops are
/// harmless but cost — the Freehand reconciliation premise).
fn passes(class: &str, ops: &[String]) -> bool {
    match class {
        "guard" => ops.contains(&"state-guard".to_string()),
        "replay" => ops.contains(&"check-replay".to_string()),
        _ => true,
    }
}

/// Modeled execution cost in micros: base + per-op (V4 permille shape,
/// scaled). Cost tracks |A_t| by construction; the live token spend is
/// tracked separately against the $5 budget.
fn modeled_cost(ops: &[String]) -> i64 {
    10_000 * (1 + ops.len() as i64)
}

fn fixed_ops(name: &str) -> Vec<String> {
    match name {
        "guard-only" => vec!["state-guard".to_string()],
        "replay-only" => vec![
            "first-failure-localizer".to_string(),
            "check-replay".to_string(),
        ],
        _ => vec![],
    }
}

/// Best fixed arm on the dev split (first of each pair), deterministic.
fn best_fixed(tasks: &[LvTask]) -> (&'static str, f64) {
    let dev: Vec<&LvTask> = tasks
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, t)| t)
        .collect();
    let mut best = ("seed", -1.0f64);
    for arm in ["seed", "guard-only", "replay-only"] {
        let ops = fixed_ops(arm);
        let rate = dev.iter().filter(|t| passes(t.class, &ops)).count() as f64 / dev.len() as f64;
        if rate > best.1 {
            best = (arm, rate);
        }
    }
    best
}

/// Scope-only composer prompt (no implementations, no hashes, no payloads).
fn composer_prompt(task: &LvTask, library: &[HarnessOp]) -> String {
    let mut scopes = String::new();
    for op in library {
        scopes.push_str(&format!(
            "- id: {}\n  applies when: {}\n  never when: {}\n  effects: {}\n",
            op.id,
            if op.scope.positive.is_empty() {
                "(none stated)".to_string()
            } else {
                op.scope.positive.join("; ")
            },
            if op.scope.exclusions.is_empty() {
                "(none)".to_string()
            } else {
                op.scope.exclusions.join("; ")
            },
            if op.scope.expected_effects.is_empty() {
                "(none stated)".to_string()
            } else {
                op.scope.expected_effects.join("; ")
            },
        ));
    }
    format!(
        "You are the harness composer. Read the task, then pick the MINIMAL set of \
         control ops whose scope applies (possibly none).\n\nTask:\n{}\n\nAvailable ops (scopes only):\n{}\n\
         Reply as JSON ONLY, no prose, no code fences: \
         {{\"decision\": \"keep_seed\" | \"compose\", \"ops\": [\"<op-id>\", ...], \
         \"rationale\": \"<one sentence>\"}}. \
         Use \"keep_seed\" with \"ops\": [] when no scope applies.",
        task.text, scopes
    )
}

/// One live composition judgment. Returns the chosen op-id set (sorted,
/// deduped, known ids only — unknown ids are reported for the NC5
/// fallback) plus usage. One repair on parse failure.
async fn ask_compose(
    gateway: &mm_agentstream::LlmGateway,
    task: &LvTask,
    library: &[HarnessOp],
    seed_no: usize,
) -> (Vec<String>, Vec<String>, u32, u32, i64) {
    let known: BTreeSet<&str> = library.iter().map(|op| op.id.as_str()).collect();
    let prompt = composer_prompt(task, library);
    let mut current = prompt.clone();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.7)
            .await
            .unwrap_or_else(|error| {
                panic!("live compose {} seed {seed_no} failed: {error}", task.id)
            });
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            let decision = json.get("decision").and_then(|v| v.as_str()).unwrap_or("");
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
                let mut chosen: Vec<String> = ops
                    .iter()
                    .filter(|id| known.contains(id.as_str()))
                    .cloned()
                    .collect();
                chosen.sort();
                chosen.dedup();
                // Library order is deps-first, so sorting into library order
                // satisfies dependency-order diagnostics deterministically.
                let order: BTreeMap<&str, usize> = library
                    .iter()
                    .enumerate()
                    .map(|(i, op)| (op.id.as_str(), i))
                    .collect();
                chosen.sort_by_key(|id| order.get(id.as_str()).copied().unwrap_or(usize::MAX));
                let unknown: Vec<String> = ops
                    .iter()
                    .filter(|id| !known.contains(id.as_str()))
                    .cloned()
                    .collect();
                return (chosen, unknown, tokens_in, tokens_out, cost);
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY \
             {{\"decision\": \"keep_seed\" | \"compose\", \"ops\": [...], \
             \"rationale\": \"<one sentence>\"}}.\n\n{prompt}"
        );
    }
    panic!(
        "live compose {} seed {seed_no} unparseable after 1 repair",
        task.id
    );
}

/// Compile the chosen set; invalid intents fall back to seed (recorded).
fn compile_or_seed(
    ops: &[String],
    library: &[HarnessOp],
    config: &HarnessConfig,
    seed: &HarnessGraph,
    available: &AvailableContext,
) -> (Vec<String>, Vec<String>) {
    if ops.is_empty() {
        return (vec![], vec![]);
    }
    match compile(config, library, seed, ops, available) {
        Ok(plan) => (plan.ops, vec![]),
        Err(error) => (
            vec![],
            error.diagnostics.iter().map(|d| d.code.clone()).collect(),
        ),
    }
}

/// Run the full 6-task × 3-seed round. Returns per-task (majority ops,
/// per-seed ops, fallbacks, live spend) in task order.
#[allow(clippy::too_many_lines)]
async fn run_round(
    gateway: &mm_agentstream::LlmGateway,
    what: &str,
) -> (
    Vec<(String, String, Vec<String>, Vec<Vec<String>>, Vec<String>)>,
    i64,
    u32,
    u32,
) {
    let tasks = tasks_6();
    let library = library_3();
    let config = HarnessConfig::default();
    let seed = HarnessGraph::seed();
    let available = AvailableContext {
        files: BTreeSet::new(),
        env_vars: BTreeSet::new(),
        services: BTreeSet::new(),
    };
    let mut rows = Vec::new();
    let mut live_micros = 0i64;
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    for task in &tasks {
        let mut seed_ops: Vec<Vec<String>> = Vec::new();
        let mut unknowns: Vec<String> = Vec::new();
        for seed_no in 0..3 {
            let (chosen, unknown, tin, tout, cost) =
                ask_compose(gateway, task, &library, seed_no).await;
            live_micros += cost;
            live_in += tin;
            live_out += tout;
            seed_ops.push(chosen);
            unknowns.extend(unknown);
        }
        // Majority vote on the chosen set; a 3-way tie keeps the seed
        // (minimal-first default, O6).
        let mut counts: BTreeMap<Vec<String>, usize> = BTreeMap::new();
        for ops in &seed_ops {
            *counts.entry(ops.clone()).or_default() += 1;
        }
        let top = counts
            .iter()
            .max_by_key(|(_, n)| **n)
            .map(|(ops, _)| ops.clone());
        let majority = match top {
            Some(ops) if counts[&ops] >= 2 => ops,
            _ => vec![],
        };
        let (final_ops, diagnostics) =
            compile_or_seed(&majority, &library, &config, &seed, &available);
        let mut fallbacks = diagnostics;
        if !unknowns.is_empty() {
            unknowns.sort();
            unknowns.dedup();
            fallbacks.push(format!("unknown-op:{}", unknowns.join(",")));
        }
        rows.push((
            task.id.to_string(),
            task.class.to_string(),
            final_ops,
            seed_ops,
            fallbacks,
        ));
    }
    assert!(
        live_micros <= LV05_BUDGET_MICROS,
        "LV-5 {what} live spend {live_micros} exceeds budget {LV05_BUDGET_MICROS}"
    );
    let _ = what;
    (rows, live_micros, live_in, live_out)
}

#[tokio::test]
async fn lv05_per_task_vs_fixed() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let (rows, live_micros, live_in, live_out) = run_round(&gateway, "per-task").await;

    let tasks = tasks_6();
    let (best_name, _) = best_fixed(&tasks);
    let fixed = fixed_ops(best_name);
    let mut wins = 0u32;
    let mut per_task_passes = 0u32;
    let mut fixed_passes = 0u32;
    let mut modeled_per_task = 0i64;
    let mut modeled_fixed = 0i64;
    let mut cases = Vec::new();
    for ((id, class, final_ops, seed_ops, fallbacks), task) in rows.iter().zip(tasks.iter()) {
        assert_eq!(*id, task.id);
        let per_ok = passes(class, final_ops);
        let fix_ok = passes(class, &fixed);
        per_task_passes += u32::from(per_ok);
        fixed_passes += u32::from(fix_ok);
        if per_ok >= fix_ok {
            wins += 1;
        }
        modeled_per_task += modeled_cost(final_ops);
        modeled_fixed += modeled_cost(&fixed);
        cases.push(serde_json::json!({
            "task": id,
            "class": class,
            "majority_ops": final_ops,
            "seed_ops": seed_ops,
            "fallbacks": fallbacks,
            "per_task_pass": per_ok,
            "fixed_pass": fix_ok,
        }));
    }
    let rate_per = per_task_passes as f64 / rows.len() as f64;
    let rate_fixed = fixed_passes as f64 / rows.len() as f64;
    let ok_paired = wins >= 4;
    let ok_mean = rate_per >= rate_fixed;
    let verdict = if ok_paired && ok_mean { "pass" } else { "fail" };
    for (id, class, final_ops, seed_ops, _) in &rows {
        eprintln!("LV-5 per-task round: {id} [{class}] majority={final_ops:?} seeds={seed_ops:?}");
    }

    let fixture = serde_json::json!({
        "eval": "lv05_per_task_vs_fixed",
        "model": LIVE_MODEL,
        "seeds_per_task": 3,
        "temperature": 0.7,
        "best_fixed_arm": best_name,
        "fixed_rate": rate_fixed,
        "per_task_rate": rate_per,
        "paired_wins": wins,
        "modeled_cost_per_task": modeled_per_task,
        "modeled_cost_fixed": modeled_fixed,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
        "cases": cases,
    });
    let fixture_path = write_fixture("lv05_pertask", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv05_per_task_vs_fixed",
        "verdict": verdict,
        "tasks": 6,
        "paired_wins": wins,
        "per_task_rate": rate_per,
        "fixed_rate": rate_fixed,
        "best_fixed_arm": best_name,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv05", eval).expect("report write failed");
    eprintln!(
        "LV-5 per-task-vs-fixed {verdict} ({wins}/6 paired, rate {rate_per} vs fixed {rate_fixed} \
         [{best_name}], {live_micros} micros) → {}",
        path.display()
    );
    assert!(
        ok_paired,
        "per-task must match-or-beat best-fixed ({best_name}) on ≥4/6 tasks, got {wins}/6"
    );
    assert!(
        ok_mean,
        "per-task mean {rate_per} must be ≥ fixed mean {rate_fixed}"
    );
}

#[tokio::test]
async fn lv05_mandatory_penalty() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let (rows, live_micros, live_in, live_out) = run_round(&gateway, "mandatory").await;

    let tasks = tasks_6();
    let library = library_3();
    let config = HarnessConfig::default();
    let seed = HarnessGraph::seed();
    let available = AvailableContext {
        files: BTreeSet::new(),
        env_vars: BTreeSet::new(),
        services: BTreeSet::new(),
    };
    // Mandatory graph: every op on every task (the fixed maximal arm).
    let mandatory: Vec<String> = library.iter().map(|op| op.id.clone()).collect();
    let (mandatory_ops, diagnostics) =
        compile_or_seed(&mandatory, &library, &config, &seed, &available);
    assert!(
        diagnostics.is_empty(),
        "mandatory arm must compile cleanly, got {diagnostics:?}"
    );
    assert_eq!(mandatory_ops.len(), 3);

    let mut per_task_passes = 0u32;
    let mut mandatory_passes = 0u32;
    let mut modeled_per_task = 0i64;
    let modeled_mandatory = tasks
        .iter()
        .map(|_| modeled_cost(&mandatory_ops))
        .sum::<i64>();
    for ((id, class, final_ops, _, _), task) in rows.iter().zip(tasks.iter()) {
        assert_eq!(*id, task.id);
        per_task_passes += u32::from(passes(class, final_ops));
        mandatory_passes += u32::from(passes(class, &mandatory_ops));
        modeled_per_task += modeled_cost(final_ops);
    }
    let rate_per = per_task_passes as f64 / rows.len() as f64;
    let rate_mand = mandatory_passes as f64 / rows.len() as f64;
    let ok_no_gain = rate_mand <= rate_per;
    let ok_penalty = modeled_mandatory > modeled_per_task;
    let verdict = if ok_no_gain && ok_penalty {
        "pass"
    } else {
        "fail"
    };
    for (id, class, final_ops, seed_ops, _) in &rows {
        eprintln!("LV-5 mandatory round: {id} [{class}] majority={final_ops:?} seeds={seed_ops:?}");
    }
    eprintln!(
        "LV-5 mandatory arm: ops={mandatory_ops:?} rate={rate_mand} modeled={modeled_mandatory}"
    );

    let fixture = serde_json::json!({
        "eval": "lv05_mandatory_penalty",
        "model": LIVE_MODEL,
        "seeds_per_task": 3,
        "temperature": 0.7,
        "mandatory_ops": mandatory_ops,
        "mandatory_rate": rate_mand,
        "per_task_rate": rate_per,
        "modeled_cost_mandatory": modeled_mandatory,
        "modeled_cost_per_task": modeled_per_task,
        "per_task_ops": rows.iter().map(|(id, _, ops, _, _)| serde_json::json!({
            "task": id, "ops": ops, "ops_count": ops.len(),
        })).collect::<Vec<_>>(),
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv05_mandatory", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv05_mandatory_penalty",
        "verdict": verdict,
        "tasks": 6,
        "mandatory_rate": rate_mand,
        "per_task_rate": rate_per,
        "modeled_cost_mandatory": modeled_mandatory,
        "modeled_cost_per_task": modeled_per_task,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv05", eval).expect("report write failed");
    eprintln!(
        "LV-5 mandatory-penalty {verdict} (accuracy {rate_mand} vs {rate_per}, modeled cost \
         {modeled_mandatory} vs {modeled_per_task}, {live_micros} micros) → {}",
        path.display()
    );
    assert!(
        ok_no_gain,
        "mandatory accuracy {rate_mand} must show no gain over per-task {rate_per}"
    );
    assert!(
        ok_penalty,
        "mandatory cost {modeled_mandatory} must be strictly worse than per-task {modeled_per_task}"
    );
}
