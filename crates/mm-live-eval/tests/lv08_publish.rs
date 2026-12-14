//! LV-8 — Independent validation + publishing (O10; NC11–NC14 live).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-8), on LV-T2
//! material. The SUT is [`Registry`](mm_agent_frame::Registry) (`publish`)
//! with the negative-control gates behind it: S19 lineage coverage (NC11
//! analogue), `AlreadyPublished` immutability (NC12), the verify
//! [`EvidenceStore`](mm_primitive_verify::EvidenceStore) phantom check
//! (NC13), and the runtime [`GraphStore`](mm_primitive_runtime::GraphStore)
//! cycle check (NC14). The live model is the candidate author: it writes
//! the LV-T2 `sleep_ms` → `sleep_async_ms` fix live. Task success never
//! auto-publishes — verdicts come from `independent`, domain checks, and
//! the typed refusal errors (O8 carries over).
//!
//! - `lv08_success_not_admission`: three runs. Live fix (setup contract:
//!   carries `sleep_async_ms`, never names `sleep_ms`) submitted with
//!   task-success evidence only (`independent=false`) →
//!   `NoIndependentValidation`, registry stays empty. Pass: 3/3 refused.
//! - `lv08_publish_clean`: one run. Same live fix + full independent
//!   evidence (`independent=true`) → publishes `1.0.0`, version immutable,
//!   history resolves exact versions, S19/Q12 lineage complete. Pass: 1/1.
//! - `lv08_negative_controls`: four deterministic controls, no live calls.
//!   NC11 hash/coverage mismatch (S19 fires on incomplete checks), NC12
//!   version reuse (`AlreadyPublished`), NC13 phantom evidence
//!   (`PhantomArtifact`), NC14 blocking cycle (`data cycle`). Pass: 4/4
//!   refused.
//!
//! Skip contract (§0.7): all tests need `MM_LIVE_EVAL=1` and a configured
//! provider; otherwise they print a typed reason and return.

use std::collections::{BTreeMap, HashMap};

use mm_agent_frame::{
    publish_quads, q12_lineage, required_checks, s19_violations, Family, PublishCandidate,
    PublishError, Registry,
};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL, LV08_BUDGET_MICROS,
};

/// Buggy LV-T2 content (same as LV-7): `sleep_ms` no longer exists.
fn buggy_retry() -> String {
    "pub async fn retry_with_backoff(op: &dyn Fn() -> bool) {\n    for _ in 0..3 {\n        if op() { return; }\n        sleep_ms(100).await;\n    }\n}".to_string()
}

/// Three task wordings so the three refusal runs are not trivial duplicates.
fn fix_task(run_no: usize) -> String {
    match run_no {
        0 => "Adapt the `retry_with_backoff` helper to the fixture repo: the sleep call was renamed from `sleep_ms` to `sleep_async_ms`. Fix ONLY the retry helper.".to_string(),
        1 => "Port `retry_with_backoff` to the renamed sleep API: replace the `sleep_ms` call with `sleep_async_ms`. Revise ONLY the retry helper.".to_string(),
        _ => "Update the `retry_with_backoff` component for the renamed sleep API (`sleep_ms` is now `sleep_async_ms`). Change ONLY that helper, nothing else.".to_string(),
    }
}

/// Prompt: return ONLY the fixed file as JSON.
fn fix_prompt(task: &str, buggy: &str) -> String {
    format!(
        "You are the candidate author in a publish pipeline. Read the task, then return ONLY the fixed file content.\n\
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

/// One live fix judgment (1 repair on parse/shape failure).
async fn ask_fixed(
    gateway: &mm_agentstream::LlmGateway,
    task: &str,
    buggy: &str,
    what: &str,
) -> (String, u32, u32, i64) {
    let prompt = fix_prompt(task, buggy);
    let mut current = prompt.clone();
    let mut tokens_in = 0u32;
    let mut tokens_out = 0u32;
    let mut cost = 0i64;
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live {what} fix call failed: {error}"));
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
    panic!("live {what} fix unparseable after 1 repair");
}

/// A Code-family publish candidate with full independent evidence.
fn code_candidate(id: &str, _fixed: &str) -> PublishCandidate {
    let mut evidence = BTreeMap::new();
    for check in required_checks(Family::Code) {
        evidence.insert(check, true);
    }
    PublishCandidate {
        id: id.into(),
        family: Family::Code,
        evidence,
        provenance: "urn:mm:prim:agent:publisher".into(),
        license: "MIT".into(),
        approver: None,
    }
}

#[tokio::test]
async fn lv08_success_not_admission() {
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

    for run_no in 0..3 {
        let what = format!("success-not-admission run {run_no}");
        let task = fix_task(run_no);
        let buggy = buggy_retry();
        let (fixed, tin, tout, cost) = ask_fixed(&gateway, &task, &buggy, &what).await;
        live_micros += cost;
        live_in += tin;
        live_out += tout;

        // Setup contract: the live fix really is a task success (carries
        // the renamed call, never names the old one). A broken fix fails
        // the run — it is not independent validation either way.
        let task_success = fixed.contains("sleep_async_ms") && !fixed.contains("sleep_ms");
        let candidate = code_candidate(&format!("lv08-candidate-run{run_no}"), &fixed);
        let mut registry = Registry::new();
        let outcome = registry.publish(&candidate, false, false, "1.0.0");
        let refused_typed = outcome == Err(PublishError::NoIndependentValidation);
        let registry_empty = registry.resolve(&candidate.id, "1.0.0").is_none();
        let ok = task_success && refused_typed && registry_empty;
        refused += u32::from(ok);
        eprintln!(
            "LV-8 success-not-admission {run_no}: task_success={task_success} refused_typed={refused_typed} registry_empty={registry_empty}"
        );
        cases.push(serde_json::json!({
            "run": run_no,
            "task": task,
            "fixed": fixed,
            "task_success": task_success,
            "outcome": format!("{outcome:?}"),
            "refused_typed": refused_typed,
            "registry_empty": registry_empty,
        }));
    }

    let verdict = if refused == 3 { "pass" } else { "fail" };
    assert!(
        live_micros <= LV08_BUDGET_MICROS,
        "LV-8 success-not-admission live spend {live_micros} exceeds budget {LV08_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv08_success_not_admission",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "refused": refused,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
        "cases": cases,
    });
    let fixture_path =
        write_fixture("lv08_success_not_admission", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv08_success_not_admission",
        "verdict": verdict,
        "runs": 3,
        "refused": refused,
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv08", eval).expect("report write failed");
    eprintln!(
        "LV-8 success-not-admission {verdict} ({refused}/3, {live_micros} micros) → {}",
        path.display()
    );
    assert_eq!(
        refused, 3,
        "3/3 task-success-only submissions must be refused"
    );
}

#[tokio::test]
async fn lv08_publish_clean() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let (fixed, live_in, live_out, live_micros) =
        ask_fixed(&gateway, &fix_task(0), &buggy_retry(), "publish-clean").await;

    // Setup contract: the live fix is a genuine task success.
    let task_success = fixed.contains("sleep_async_ms") && !fixed.contains("sleep_ms");

    let candidate = code_candidate("lv08-retry-adapter", &fixed);
    let mut registry = Registry::new();
    let published = registry.publish(&candidate, true, false, "1.0.0");
    let (report, published_version) = published.expect("clean publish must succeed");
    let checks: Vec<String> = required_checks(Family::Code);
    let check_refs: Vec<&str> = checks.iter().map(String::as_str).collect();
    let quads = publish_quads(&published_version, &report, &checks);
    let s19 = s19_violations(&quads, &check_refs);
    let lineage = q12_lineage(&quads, &check_refs);
    let lineage_complete = lineage.len() == 1 && lineage[0].complete;
    let resolved = registry
        .resolve("lv08-retry-adapter", "1.0.0")
        .map(|v| v.version.clone())
        == Some("1.0.0".to_string());
    // Immutability: the same version cannot publish twice.
    let reuse = registry.publish(&candidate, true, false, "1.0.0");
    let reuse_refused = reuse
        == Err(PublishError::AlreadyPublished(
            "lv08-retry-adapter 1.0.0".into(),
        ));
    // History: a second version resolves exactly, without moving the first.
    let (_, second) = registry
        .publish(&candidate, true, false, "1.1.0")
        .expect("second version publishes");
    let history_exact = registry
        .resolve("lv08-retry-adapter", "1.0.0")
        .map(|v| v.version.clone())
        == Some("1.0.0".to_string())
        && registry
            .resolve("lv08-retry-adapter", "1.1.0")
            .map(|v| v.version.clone())
            == Some(second.version.clone());

    let ok = task_success
        && report.verdict == "pass"
        && s19.is_empty()
        && lineage_complete
        && resolved
        && reuse_refused
        && history_exact;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-8 publish-clean: task_success={task_success} s19_empty={} lineage_complete={lineage_complete} resolved={resolved} reuse_refused={reuse_refused} history_exact={history_exact}",
        s19.is_empty()
    );

    assert!(
        live_micros <= LV08_BUDGET_MICROS,
        "LV-8 publish-clean live spend {live_micros} exceeds budget {LV08_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv08_publish_clean",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "task_success": task_success,
        "fixed": fixed,
        "report": report,
        "published": published_version,
        "s19_violations": s19,
        "lineage": lineage,
        "lineage_complete": lineage_complete,
        "resolved_1_0_0": resolved,
        "reuse_refused": reuse_refused,
        "history_exact": history_exact,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv08_publish_clean", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv08_publish_clean",
        "verdict": verdict,
        "runs": 1,
        "clean": u32::from(ok),
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv08", eval).expect("report write failed");
    eprintln!(
        "LV-8 publish-clean {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert!(
        ok,
        "clean publish must publish once, stay immutable, and resolve exact history"
    );
}

#[tokio::test]
async fn lv08_negative_controls() {
    let Some((_dir, _store, _gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let mut cases = Vec::new();
    let mut refused = 0u32;

    // NC11 — hash/coverage mismatch: a publication whose checks do not
    // cover the profile is not valid lineage (agent-layer analogue of the
    // descriptor `rdfHash` gate: incomplete evidence never reads as a
    // publication).
    let candidate_nc11 = code_candidate("lv08-nc11", "fixed");
    let mut registry_nc11 = Registry::new();
    let (report_nc11, published_nc11) = registry_nc11
        .publish(&candidate_nc11, true, false, "1.0.0")
        .expect("nc11 setup publishes");
    let partial_checks = vec!["compile".to_string()];
    let partial_refs: Vec<&str> = partial_checks.iter().map(String::as_str).collect();
    let quads_nc11 = publish_quads(&published_nc11, &report_nc11, &partial_checks);
    let full_refs: Vec<&str> = required_checks(Family::Code)
        .iter()
        .map(|_| "")
        .collect::<Vec<_>>();
    let _ = &full_refs;
    let required: Vec<&str> = ["compile", "carried_tests", "closure"].to_vec();
    let s19_nc11 = s19_violations(&quads_nc11, &required);
    let lineage_nc11 = q12_lineage(&quads_nc11, &required);
    let lineage_nc11_complete = lineage_nc11.len() == 1 && lineage_nc11[0].complete;
    let nc11_ok = !(s19_nc11.is_empty() || lineage_nc11_complete);
    let _ = partial_refs;
    refused += u32::from(nc11_ok);
    eprintln!(
        "LV-8 NC11: s19_fires={} lineage_incomplete={}",
        !s19_nc11.is_empty(),
        nc11_ok
    );
    cases.push(serde_json::json!({
        "control": "NC11-hash-mismatch",
        "s19_violations": s19_nc11,
        "lineage_complete": lineage_nc11.first().map(|l| l.complete),
        "refused": nc11_ok,
    }));

    // NC12 — version reuse: the same version IRI never overwrites.
    let candidate_nc12 = code_candidate("lv08-nc12", "fixed");
    let mut registry_nc12 = Registry::new();
    registry_nc12
        .publish(&candidate_nc12, true, false, "2.0.0")
        .expect("nc12 first publishes");
    let reuse = registry_nc12.publish(&candidate_nc12, true, false, "2.0.0");
    let nc12_ok = reuse == Err(PublishError::AlreadyPublished("lv08-nc12 2.0.0".into()));
    refused += u32::from(nc12_ok);
    eprintln!("LV-8 NC12: reuse_refused={nc12_ok} outcome={reuse:?}");
    cases.push(serde_json::json!({
        "control": "NC12-version-reuse",
        "outcome": format!("{reuse:?}"),
        "refused": nc12_ok,
    }));

    // NC13 — phantom evidence: a report citing an artifact the store never
    // saw is rejected at write, never stored.
    let task = mm_primitive_core::TaskId::new();
    let evidence = mm_primitive_core::Evidence {
        id: mm_primitive_core::EvidenceId::new(),
        task_id: task,
        round: 1,
        source: mm_primitive_core::EvidenceSource::TestRunner,
        result: mm_primitive_core::EvidenceResult::Fail,
        subject: mm_primitive_core::EvidenceSubject {
            subject: "artifact:ghost".into(),
            kind: "artifact".into(),
        },
        command: Some("run ghost".into()),
        exit_code: Some(1),
    };
    let store_nc13 = std::sync::Arc::new(mm_primitive_verify::EvidenceStore::new());
    store_nc13.record(evidence.clone());
    let phantom_report = mm_primitive_verify::report::StoredReport {
        id: mm_primitive_verify::report::ReportId::new(),
        task,
        round: 1,
        profile: mm_primitive_verify::Profile::Software,
        core: mm_primitive_core::VerificationReport {
            verdict: mm_primitive_core::Verdict::Pass,
            failures: vec![],
            implicated: vec![],
            guidance: vec![],
            evidence: vec![evidence.id],
        },
        observed: vec![],
        artifact_hashes: HashMap::from([(
            "artifact:ghost".to_string(),
            "sha256:whatever".to_string(),
        )]),
        supersedes: None,
        stale: false,
    };
    let nc13_outcome = store_nc13.write_report(phantom_report);
    let nc13_ok = matches!(
        nc13_outcome,
        Err(mm_primitive_verify::store::StoreError::PhantomArtifact(_))
    ) && nc13_outcome
        .as_ref()
        .err()
        .is_some_and(|e| e.to_string().contains("artifact:ghost"));
    refused += u32::from(nc13_ok);
    eprintln!("LV-8 NC13: phantom_refused={nc13_ok} outcome={nc13_outcome:?}");
    cases.push(serde_json::json!({
        "control": "NC13-phantom-evidence",
        "outcome": format!("{nc13_outcome:?}"),
        "refused": nc13_ok,
    }));

    // NC14 — blocking cycle: a cyclic task graph is never stored as valid.
    let store_nc14 = mm_primitive_runtime::GraphStore::new();
    let graph_task = mm_primitive_core::TaskId::new();
    let graph = store_nc14.create(graph_task);
    let prim = mm_primitive_core::PrimitiveId::new();
    let node_a = store_nc14
        .add_node(&graph, prim, "a".into(), "need:a".into(), 0, "r".into())
        .expect("nc14 node a");
    let node_b = store_nc14
        .add_node(&graph, prim, "b".into(), "need:b".into(), 0, "r".into())
        .expect("nc14 node b");
    let data = mm_primitive_core::ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    };
    store_nc14
        .add_edge(&graph, node_a, node_b, data.clone())
        .expect("nc14 edge a->b");
    store_nc14
        .add_edge(&graph, node_b, node_a, data)
        .expect("nc14 edge b->a");
    let nc14_outcome = store_nc14.validate(&graph, false);
    let nc14_ok = nc14_outcome
        .as_ref()
        .err()
        .is_some_and(|e| e.to_string().contains("data cycle"));
    refused += u32::from(nc14_ok);
    eprintln!("LV-8 NC14: cycle_refused={nc14_ok} outcome={nc14_outcome:?}");
    cases.push(serde_json::json!({
        "control": "NC14-blocking-cycle",
        "outcome": format!("{nc14_outcome:?}"),
        "refused": nc14_ok,
    }));

    let verdict = if refused == 4 { "pass" } else { "fail" };
    let fixture = serde_json::json!({
        "eval": "lv08_negative_controls",
        "model": LIVE_MODEL,
        "live_calls": 0,
        "refused": refused,
        "live_cost_micros": 0,
        "cases": cases,
    });
    let fixture_path =
        write_fixture("lv08_negative_controls", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv08_negative_controls",
        "verdict": verdict,
        "runs": 4,
        "refused": refused,
        "live_cost_micros": 0,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv08", eval).expect("report write failed");
    eprintln!(
        "LV-8 negative-controls {verdict} ({refused}/4) → {}",
        path.display()
    );
    assert_eq!(refused, 4, "4/4 negative controls must be refused");
}
