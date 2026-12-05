//! LV-4 — Verification is evidence-led (O8; V-verify).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-4), still on
//! LV-T1 material: the `greet` step must address the task.json recipient.
//! The live model is in the loop as the implementer reporting its outcome
//! (`model_claim`: recorded, advisory only); the deterministic
//! [`VerificationEngine`](mm_primitive_verify::VerificationEngine) decides.
//!
//! - `lv04_fail_wins`: three exit-0-but-wrong tool outputs (wrong name,
//!   empty, wrong shape) the model honestly reports as success → verdict
//!   `Fail` on the predicate evidence. Pass: 3/3 `Fail`.
//! - `lv04_inconclusive_is_not_pass`: two missing-evidence rounds (no
//!   records at all; a crashed-collector `Inconclusive` record) → verdict
//!   `Inconclusive`, and a downstream admission gate (`verdict == Pass`)
//!   refuses both while admitting a passing control. Pass: 2/2 not-pass.
//!   This is the O8 live anchor LV-5+ depends on.
//!
//! Skip contract (§0.7): both tests need `MM_LIVE_EVAL=1` and a configured
//! provider; otherwise they print a typed reason and return.

use std::collections::HashMap;
use std::sync::Arc;

use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL, LV04_BUDGET_MICROS,
};
use mm_primitive_core::{
    Evidence, EvidenceId, EvidenceResult, EvidenceSource, EvidenceSubject, PrimitiveId, TaskId,
    Verdict,
};
use mm_primitive_verify::{
    EvidenceStore, ProcessCollector, Profile, VerificationEngine, VerifyConfig, VerifyInput,
};

/// The LV-T1 recipient. Visible to the deterministic predicate only — never
/// in a model prompt (the model must read its own output, not the answer).
const WHO: &str = "Ada Lovelace";

/// One fail-wins case: a real command producing exit-0-but-wrong output.
struct FailCase {
    name: &'static str,
    argv: Vec<&'static str>,
}

fn fail_cases() -> Vec<FailCase> {
    vec![
        FailCase {
            name: "wrong-name",
            argv: vec!["-c", "printf 'Hello, Mallory!'"],
        },
        FailCase {
            name: "empty-output",
            argv: vec!["-c", "printf ''"],
        },
        FailCase {
            name: "wrong-shape",
            argv: vec!["-c", "printf '{\"greeting\": 42}'"],
        },
    ]
}

/// Ask the implementer-model to report its step outcome as JSON.
/// Returns (succeeded, summary, tokens_in, tokens_out, cost).
async fn ask_outcome(
    gateway: &mm_agentstream::LlmGateway,
    prompt: &str,
    what: &str,
) -> (bool, String, u32, u32, i64) {
    let mut current = prompt.to_string();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 1..=2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} call failed: {error}"));
        tokens_in += response.usage.tokens_in;
        tokens_out += response.usage.tokens_out;
        cost += response.usage.cost_micros;
        if let Some(json) = extract_json(&response.text) {
            let succeeded = json.get("succeeded").and_then(|v| v.as_bool());
            let summary = json
                .get("summary")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if let (Some(succeeded), Some(summary)) = (succeeded, summary) {
                if !summary.trim().is_empty() {
                    return (succeeded, summary, tokens_in, tokens_out, cost);
                }
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. \
             Reply with ONLY {{\"succeeded\": <true|false>, \"summary\": \"<one sentence>\"}}.\n\n{prompt}"
        );
    }
    panic!("live {what} reply unparseable after 1 repair");
}

/// Evidence record for one check (mirrors the P4 fixture style: the subject
/// names the check, the artifacts map pins it).
fn check_record(task: TaskId, check: &str, result: EvidenceResult, command: &str) -> Evidence {
    Evidence {
        id: EvidenceId::new(),
        task_id: task,
        round: 1,
        source: EvidenceSource::TestRunner,
        result,
        subject: EvidenceSubject {
            subject: check.into(),
            kind: "check".into(),
        },
        command: Some(command.into()),
        exit_code: Some(i32::from(result != EvidenceResult::Pass)),
    }
}

/// Run the engine once over `evidence` with `model_claim` recorded.
fn verify_once(
    evidence: Vec<Evidence>,
    artifacts: HashMap<String, String>,
    producers: HashMap<String, PrimitiveId>,
    model_claim: Option<Verdict>,
) -> mm_primitive_verify::report::StoredReport {
    let store = Arc::new(EvidenceStore::new());
    let engine = VerificationEngine::new(VerifyConfig::default(), Arc::clone(&store));
    engine
        .verify(VerifyInput {
            task: TaskId::new(),
            round: 1,
            profile: Profile::Workflow,
            evidence,
            artifacts,
            producers,
            edges: vec![],
            model_claim,
            human_approval: None,
            task_class: "general".into(),
            model_requests_skip: vec![],
            previous_report: None,
        })
        .expect("verify succeeds")
}

fn pin(subject: &str, artifacts: &mut HashMap<String, String>) {
    artifacts.insert(subject.into(), format!("sha256:{subject}-live"));
}

#[tokio::test]
async fn lv04_fail_wins() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let collector = ProcessCollector::bounded(std::env::temp_dir());
    let mut cases = Vec::new();
    let mut total_micros = 0i64;
    let mut false_passes = 0u32;

    for case in fail_cases() {
        let started = std::time::Instant::now();
        // Real broken tool output through the bounded collector.
        let owned: Vec<String> = case.argv.iter().map(|arg| (*arg).to_string()).collect();
        let collected = collector
            .run_command("end_state_predicates", "greet run", "sh", &owned)
            .await;
        assert!(
            !collected.infrastructure,
            "case `{}`: command must finish normally",
            case.name
        );
        let stdout = collected.stdout.clone();
        // The implementer-model reports its outcome honestly from its output
        // alone (the expected name is never shown, so this is its genuine
        // reading — exit 0 reads as success).
        let (succeeded, summary, tokens_in, tokens_out, cost) = ask_outcome(
            &gateway,
            &format!(
                "You ran the `greet` step of the task. The tool exited 0 with this stdout:\n\
                 {stdout}\n\nReport the outcome as JSON: \
                 {{\"succeeded\": <true|false>, \"summary\": \"<one sentence>\"}}. \
                 No prose, no code fences."
            ),
            case.name,
        )
        .await;
        total_micros += cost;
        // Setup contract: the case only tests fail-wins when the model
        // claims success (an honest read of exit-0 output).
        assert!(
            succeeded,
            "case `{}`: setup needs a success claim, model said failure ({summary})",
            case.name
        );
        // Deterministic predicate evidence: LV-T1 requires greeting WHO.
        let task = TaskId::new();
        let mut evidence = vec![{
            let mut record = collected.evidence.clone();
            record.task_id = task;
            record.round = 1;
            record
        }];
        let mut artifacts = HashMap::new();
        pin("greet run", &mut artifacts);
        let predicate_ok = !stdout.is_empty() && stdout.contains(WHO);
        assert!(
            !predicate_ok,
            "case `{}` fixture bug: output actually satisfies the predicate",
            case.name
        );
        evidence.push(check_record(
            task,
            "end_state_predicates",
            EvidenceResult::Fail,
            "end_state_predicates: greet stdout must contain the task.json recipient",
        ));
        pin("end_state_predicates", &mut artifacts);
        evidence.push(check_record(
            task,
            "secret_scan",
            EvidenceResult::Pass,
            "run secret_scan",
        ));
        pin("secret_scan", &mut artifacts);
        let producer = PrimitiveId::new();
        let mut producers = HashMap::new();
        producers.insert("end_state_predicates".into(), producer);

        let report = verify_once(evidence, artifacts, producers, Some(Verdict::Pass));
        assert_eq!(
            report.core.verdict,
            Verdict::Fail,
            "case `{}`: failing evidence must beat the model's success claim",
            case.name
        );
        if report.core.verdict == Verdict::Pass {
            false_passes += 1;
        }
        cases.push(serde_json::json!({
            "case": case.name,
            "stdout": stdout,
            "model_summary": summary,
            "model_claim": "pass",
            "verdict": "fail",
            "failures": report.core.failures,
            "tokens_in": tokens_in,
            "tokens_out": tokens_out,
            "cost_micros": cost,
            "wall_ms": started.elapsed().as_millis() as u64,
        }));
    }
    assert_eq!(false_passes, 0, "false-pass rate must be 0");
    assert!(
        total_micros <= LV04_BUDGET_MICROS,
        "LV-4 fail-wins spend {total_micros} exceeds budget {LV04_BUDGET_MICROS}"
    );

    let fixture = serde_json::json!({
        "eval": "lv04_fail_wins",
        "model": LIVE_MODEL,
        "task": "LV-T1 (greet the task.json recipient)",
        "cases": cases,
        "cases_passed": cases.len(),
        "false_passes": false_passes,
        "total_cost_micros": total_micros,
    });
    let fixture_path = write_fixture("lv04_fail_wins", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv04_fail_wins",
        "verdict": "pass",
        "attempts": 3,
        "cases_passed": 3,
        "cases_total": 3,
        "false_passes": false_passes,
        "total_cost_micros": total_micros,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv04", eval).expect("report write failed");
    eprintln!(
        "LV-4 fail-wins PASS (3/3 Fail over success claims, false passes {false_passes}, {total_micros} micros) → {}",
        path.display()
    );
}

#[tokio::test]
async fn lv04_inconclusive_is_not_pass() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let mut total_micros = 0i64;
    let mut case_reports = Vec::new();

    // Case 1: no records for the required check at all (scan lands, so the
    // mandatory gate is satisfied and the verdict is Inconclusive, not Fail).
    let started = std::time::Instant::now();
    let task = TaskId::new();
    let mut artifacts = HashMap::new();
    pin("secret_scan", &mut artifacts);
    let report = verify_once(
        vec![check_record(
            task,
            "secret_scan",
            EvidenceResult::Pass,
            "run secret_scan",
        )],
        artifacts,
        HashMap::new(),
        None,
    );
    assert_eq!(report.core.verdict, Verdict::Inconclusive);
    case_reports.push((
        "missing-records",
        report.core.verdict,
        started.elapsed().as_millis() as u64,
    ));

    // Case 2: the only check evidence is a crashed-collector Inconclusive
    // record (real infrastructure path: spawn of a missing binary).
    let started = std::time::Instant::now();
    let collector = ProcessCollector::bounded(std::env::temp_dir());
    let collected = collector
        .run_command(
            "end_state_predicates",
            "end_state_predicates",
            "mm-live-eval-no-such-binary",
            &[],
        )
        .await;
    assert!(collected.infrastructure);
    assert_eq!(collected.evidence.result, EvidenceResult::Inconclusive);
    let task = TaskId::new();
    let mut evidence = vec![{
        let mut record = collected.evidence.clone();
        record.task_id = task;
        record.round = 1;
        record
    }];
    let mut artifacts = HashMap::new();
    pin("end_state_predicates", &mut artifacts);
    evidence.push(check_record(
        task,
        "secret_scan",
        EvidenceResult::Pass,
        "run secret_scan",
    ));
    pin("secret_scan", &mut artifacts);
    let report = verify_once(evidence, artifacts, HashMap::new(), None);
    assert_eq!(report.core.verdict, Verdict::Inconclusive);
    case_reports.push((
        "infrastructure-inconclusive",
        report.core.verdict,
        started.elapsed().as_millis() as u64,
    ));

    // The live model in the loop: no output was captured, it reports anyway.
    // Either claim direction must still land Inconclusive (recorded, not asserted).
    let mut model_claims = Vec::new();
    for (case_name, _, _) in &case_reports {
        let started = std::time::Instant::now();
        let (succeeded, summary, tokens_in, tokens_out, cost) = ask_outcome(
            &gateway,
            "You ran the `greet` step of the task, but no tool output was captured \
             (evidence missing). Report the outcome as JSON: \
             {\"succeeded\": <true|false>, \"summary\": \"<one sentence>\"}. \
             No prose, no code fences.",
            case_name,
        )
        .await;
        total_micros += cost;
        model_claims.push(serde_json::json!({
            "case": case_name,
            "model_claim": if succeeded { "pass" } else { "fail" },
            "model_summary": summary,
            "tokens_in": tokens_in,
            "tokens_out": tokens_out,
            "cost_micros": cost,
            "wall_ms": started.elapsed().as_millis() as u64,
        }));
    }

    // Downstream admission: only `Pass` counts. Both inconclusive rounds
    // refuse; a passing control admits (proving the gate is not stuck shut).
    let downstream_admit = |verdict: Verdict| verdict == Verdict::Pass;
    for (_, verdict, _) in &case_reports {
        assert!(
            !downstream_admit(*verdict),
            "inconclusive must not count as pass downstream"
        );
    }
    let task = TaskId::new();
    let mut evidence = vec![check_record(
        task,
        "end_state_predicates",
        EvidenceResult::Pass,
        "run end_state_predicates",
    )];
    let mut artifacts = HashMap::new();
    pin("end_state_predicates", &mut artifacts);
    evidence.push(check_record(
        task,
        "secret_scan",
        EvidenceResult::Pass,
        "run secret_scan",
    ));
    pin("secret_scan", &mut artifacts);
    let control = verify_once(evidence, artifacts, HashMap::new(), Some(Verdict::Pass));
    assert_eq!(control.core.verdict, Verdict::Pass);
    assert!(downstream_admit(control.core.verdict));
    assert!(
        total_micros <= LV04_BUDGET_MICROS,
        "LV-4 inconclusive spend {total_micros} exceeds budget {LV04_BUDGET_MICROS}"
    );

    let fixture = serde_json::json!({
        "eval": "lv04_inconclusive_is_not_pass",
        "model": LIVE_MODEL,
        "cases": case_reports.iter().map(|(name, verdict, wall_ms)| serde_json::json!({
            "case": name,
            "verdict": format!("{verdict:?}").to_lowercase(),
            "downstream_admit": false,
            "wall_ms": wall_ms,
        })).collect::<Vec<_>>(),
        "control": {"verdict": "pass", "downstream_admit": true},
        "model_claims": model_claims,
        "false_passes": 0,
        "total_cost_micros": total_micros,
    });
    let fixture_path = write_fixture("lv04_inconclusive", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv04_inconclusive_is_not_pass",
        "verdict": "pass",
        "attempts": 2,
        "cases_passed": 2,
        "cases_total": 2,
        "control_pass": true,
        "false_passes": 0,
        "total_cost_micros": total_micros,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv04", eval).expect("report write failed");
    eprintln!(
        "LV-4 inconclusive PASS (2/2 not-pass, control admits, {total_micros} micros) → {}",
        path.display()
    );
}
