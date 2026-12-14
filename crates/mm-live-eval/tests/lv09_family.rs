//! LV-9 — Family breadth (Code / Math-probe / Knowledge / Dev / Navigation).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-9). Each
//! family works live at least once: the live model authors family content
//! (a fix, a method pick, an answer, two edited files, a need paraphrase)
//! and the family's deterministic checkers decide the verdict — evidence
//! first, never the model asserting its own success (O8 carries over).
//!
//! - `lv09_code` (LV-T2): the model adapts `retry_with_backoff`
//!   (`sleep_ms` → `sleep_async_ms`) live; the code-frame contract path
//!   decides: `Assessor` Suitable, `AdaptOutput::validate` green, carried
//!   ledger complete (one Retained, one Rewritten naming the export).
//!   Pass: fix carries the rename + all three checks green.
//! - `lv09_math_probe` (Lean-attempt probe): the model picks a method
//!   contract live from three candidates; `MathCoordinator::prove` selects
//!   deterministically with `DeterministicAssessor` and compiles the
//!   scaffold with `StubLeanRunner`. Pass: the live pick matches the
//!   deterministic selection, and `verify_math` tracks the kernel — `Pass`
//!   on the accepting stub, `Fail` on the failing stub (contract path, not
//!   proving power, per the plan).
//! - `lv09_knowledge` (LV-T3): two-paragraph brief with a planted
//!   contradiction (March 90 days vs November 30 days). The model quotes
//!   the newer brief exactly, answers in the quote's words, and flags the
//!   conflict. Pass: the answer grounds through `GroundingGate`
//!   (LexicalJudge) on the newer span, the conflict names the older value,
//!   and `PreservationGate` retains both meanings (not blocked).
//! - `lv09_dev` (LV-T5): `UserId: i64 → u64` ripple. The model authors both
//!   fixed consumers live; `ExecutionHarness` stages them and runs a real
//!   `cargo build` plus the held-out suite (hidden from the model path).
//!   Pass: ripple staged, impact closure covers both consumers, build and
//!   held-out green, holdout unreadable through the harness.
//! - `lv09_navigation` (LV-T6): the model paraphrases the need live; the
//!   need-driven coordinator resolves it over a small space holding the
//!   retry policy. Pass: need `Resolved` within ρ routings (`ρ = 3`),
//!   demand inequality holds, synthesis complete with an answer, and the
//!   Navigation verification verdict is `Pass`.
//!
//! Skip contract (§0.7): all tests need `MM_LIVE_EVAL=1` and a configured
//! provider; otherwise they print a typed reason and return.

use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL, LV09_BUDGET_MICROS,
};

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

/// Buggy LV-T2 content: `sleep_ms` no longer exists in the fixture repo.
fn buggy_retry() -> String {
    "pub async fn retry_with_backoff(op: &dyn Fn() -> bool) {\n    for _ in 0..3 {\n        if op() { return; }\n        sleep_ms(100).await;\n    }\n}".to_string()
}

#[tokio::test]
async fn lv09_code() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let buggy = buggy_retry();
    let prompt = format!(
        "You are the candidate author adapting a carried component. Read the task, then return ONLY the fixed file content.\n\
         \nTask:\nAdapt the `retry_with_backoff` helper to the fixture repo: the sleep call was renamed from `sleep_ms` to `sleep_async_ms`. Fix ONLY the retry helper.\n\
         \nBuggy retry helper:\n```\n{buggy}\n```\n\
         \nRequirements:\n\
         - replace the `sleep_ms` call with `sleep_async_ms` (keep the retry loop shape and the function name `retry_with_backoff`);\n\
         - return the complete fixed file, nothing else.\n\
         \nReply as JSON ONLY, no prose, no code fences: {{\"implementation\": \"<complete fixed file content>\"}}."
    );
    let (json, live_in, live_out, live_micros) = ask_json(&gateway, &prompt, "code adapt").await;
    let implementation = json
        .get("implementation")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // Setup contract: the live fix really is the adaptation.
    let carries_fix =
        implementation.contains("sleep_async_ms") && !implementation.contains("sleep_ms");

    // Code-frame contract path, all deterministic.
    let contract = mm_code_frame::ComponentContract {
        exports: vec!["fn:retry_with_backoff".into()],
        behavior: vec!["retry-with-backoff".into()],
        module_path: "src/retry.rs".into(),
        external: vec![],
    };
    let closure = mm_code_frame::DependencyClosure {
        internal: vec![],
        external: vec![],
    };
    let assess = mm_code_frame::Assessor::assess(&mm_code_frame::AssessRequest {
        contract: contract.clone(),
        closure: closure.clone(),
        capability: vec!["retry-with-backoff".into()],
        target: mm_code_frame::TargetContext {
            module_path: "src/retry.rs".into(),
            required_exports: vec!["fn:retry_with_backoff".into()],
            sibling_signatures: vec![],
        },
        pinned_externals: vec![],
    });
    let assess_suitable = assess == mm_code_frame::AssessVerdict::Suitable;
    let adapt_ok = mm_code_frame::AdaptOutput {
        implementation: implementation.clone(),
        contract: contract.clone(),
        closure: closure.clone(),
        outgoing: vec![],
        dispositions: vec![],
        execution_log: vec![],
    }
    .validate(
        &["retry-with-backoff".to_string()],
        &["fn:retry_with_backoff".to_string()],
    )
    .is_ok();

    // Carried tests: one retained, one rewritten (the rewrite must still
    // exercise the carried export — otherwise it tests nothing).
    let carried = vec![
        mm_code_frame::CarriedTest {
            name: "retry-eventually-succeeds".into(),
            backend: "rust".into(),
            command: vec!["test".into(), "retry".into()],
        },
        mm_code_frame::CarriedTest {
            name: "retry-backoff-uses-async-sleep".into(),
            backend: "rust".into(),
            command: vec!["test".into(), "async_sleep".into()],
        },
    ];
    let rewrite_source =
        "#[test]\nfn retry_backoff_uses_async_sleep() {\n    let _ = retry_with_backoff;\n}\n";
    let rewrite_names_export =
        mm_code_frame::validate_rewrite(&contract, &carried[1].name, rewrite_source).is_ok();
    let mut ledger = mm_code_frame::DispositionLedger::new();
    ledger.record(mm_code_frame::Disposition {
        test: carried[0].name.clone(),
        kind: mm_code_frame::DispositionKind::Retained,
        justification: "passes unchanged after the rename".into(),
    });
    ledger.record(mm_code_frame::Disposition {
        test: carried[1].name.clone(),
        kind: mm_code_frame::DispositionKind::Rewritten,
        justification: "rewritten for the renamed sleep API".into(),
    });
    let ledger_green =
        rewrite_names_export && ledger.validate(&carried).is_ok() && ledger.complete_for(&carried);

    let ok = carries_fix && assess_suitable && adapt_ok && ledger_green;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-9 code: carries_fix={carries_fix} assess_suitable={assess_suitable} adapt_ok={adapt_ok} ledger_green={ledger_green}"
    );
    assert!(
        live_micros <= LV09_BUDGET_MICROS,
        "LV-9 code live spend {live_micros} exceeds budget {LV09_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv09_code",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "carries_fix": carries_fix,
        "assess": format!("{assess:?}"),
        "assess_suitable": assess_suitable,
        "adapt_ok": adapt_ok,
        "rewrite_names_export": rewrite_names_export,
        "ledger_green": ledger_green,
        "implementation": implementation,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv09_code", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv09_code",
        "verdict": verdict,
        "runs": 1,
        "code_green": u32::from(ok),
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv09", eval).expect("report write failed");
    eprintln!(
        "LV-9 code {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert!(ok, "live-adapted code must carry the fix with a Suitable assess, valid adapt, and green carried ledger");
}

/// One method contract for the 3-way math probe.
fn math_contract(
    id: &str,
    description: &str,
    head: &str,
    subterms: &[&str],
    tactic: &str,
) -> mm_math_frame::MethodContract {
    let scaffold = format!("theorem {id}_ok : True := trivial\n");
    mm_math_frame::MethodContract {
        id: id.into(),
        name: format!("{id} method"),
        description: description.into(),
        parameters: vec!["n".into()],
        typical_target: format!("goals headed by {head}"),
        applicability: format!("applies to {id} goals"),
        exclusions: String::new(),
        domains: vec!["general".into()],
        domain_uncertain: false,
        preconditions: vec![mm_math_frame::FormalCondition {
            predicate: "wellformed".into(),
            args: vec!["goal".into()],
        }],
        target: mm_math_frame::FormalStatement {
            text: format!("{head} property"),
            head: head.into(),
            subterms: subterms.iter().map(|item| (*item).into()).collect(),
        },
        action: mm_math_frame::ProofAction {
            tactic: tactic.into(),
            args: vec!["n".into()],
        },
        scaffold: mm_math_frame::LeanArtifactRef::from_bytes(
            &format!("{id}.lean"),
            scaffold.as_bytes(),
        ),
        scaffold_source: scaffold,
        obligations: vec![mm_math_frame::FormalObligation {
            statement: format!("{id} side condition holds"),
        }],
        verified_material: vec![mm_math_frame::VerifiedMaterial {
            id: format!("{id}-material"),
            summary: format!("worked {id} case"),
        }],
        verification_record: format!("vr-{id}-01"),
        depends_on: Vec::new(),
        version: "1.0.0".into(),
    }
}

#[tokio::test]
async fn lv09_math_probe() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let library = vec![
        math_contract(
            "induction-nat",
            "reasoning about counting numbers by stepwise descent",
            "forall-nat",
            &["succ", "zero", "motive"],
            "induction",
        ),
        math_contract(
            "cases-bool",
            "dichotomy on binary truth values",
            "match-bool",
            &["true", "false"],
            "cases",
        ),
        math_contract(
            "rewrite-add",
            "equational replacement for summations",
            "eq-add",
            &["lhs", "rhs", "add"],
            "rewrite",
        ),
    ];
    let goal = mm_math_frame::Goal {
        text: "forall-nat succ zero motive".into(),
        head: "forall-nat".into(),
        subterms: vec!["succ".into(), "zero".into(), "motive".into()],
        domain: "general".into(),
    };
    let config = mm_math_frame::MathConfig {
        max_compilations: 2,
        runoff_top: 10,
        selection_batch: 16,
        forbid_sorry: true,
        allowed_axioms: vec![
            "propext".into(),
            "Classical.choice".into(),
            "Quot.sound".into(),
        ],
        compile_timeout_ms: 5_000,
    };

    // Deterministic selection + accepting compile: the kernel decides.
    let coordinator = mm_math_frame::MathCoordinator::new(config.clone());
    let mut accepting = mm_math_frame::StubLeanRunner::accepting();
    let scaffold = library[0].scaffold_source.clone();
    let accept_report = coordinator
        .prove(
            &library,
            &goal,
            &mm_math_frame::DeterministicAssessor,
            &mut accepting,
            |_, _| scaffold.clone(),
        )
        .await
        .expect("accepting prove runs");
    let selected = accept_report.selected.clone();
    let accept_attempt = accept_report.attempt.clone().expect("accepting attempt");
    let accept_verdict = mm_math_frame::verify_math(&accept_attempt).verdict;

    // The live model picks from the same three candidates (selection fields
    // only — descriptions and targets, never scaffolds or tactics).
    let prompt = "You are selecting a proof method for a goal. Read the goal and the three candidate methods, then reply with your pick.\n\
         \nGoal: forall-nat succ zero motive (reasoning about counting numbers; head: forall-nat).\n\
         \nCandidates (id — description — typical target):\n\
         - induction-nat — reasoning about counting numbers by stepwise descent — goals headed by forall-nat\n\
         - cases-bool — dichotomy on binary truth values — goals headed by match-bool\n\
         - rewrite-add — equational replacement for summations — goals headed by eq-add\n\
         \nReply as JSON ONLY, no prose, no code fences: {\"contract_id\": \"<one of the three ids>\", \"reason\": \"<one sentence>\"}.";
    let (json, live_in, live_out, live_micros) = ask_json(&gateway, prompt, "math select").await;
    let picked = json
        .get("contract_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let reason = json
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // Failing compile: the same selection path, a kernel that rejects the
    // scaffold — the verdict must track the compile outcome, not the pick.
    let mut failing = mm_math_frame::StubLeanRunner::failing_on("trivial");
    let fail_report = coordinator
        .prove(
            &library,
            &goal,
            &mm_math_frame::DeterministicAssessor,
            &mut failing,
            |_, _| scaffold.clone(),
        )
        .await
        .expect("failing prove runs");
    let fail_verdict =
        mm_math_frame::verify_math(&fail_report.attempt.clone().expect("failing attempt")).verdict;

    let selection_sensible = selected.as_deref() == Some("induction-nat");
    let pick_matches = Some(picked.clone()) == selected;
    let accept_pass = accept_verdict == mm_primitive_core::Verdict::Pass;
    let fail_fail = fail_verdict == mm_primitive_core::Verdict::Fail;
    let ok = selection_sensible && pick_matches && accept_pass && fail_fail;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-9 math: selected={selected:?} picked={picked} accept={accept_verdict:?} fail={fail_verdict:?}"
    );
    assert!(
        live_micros <= LV09_BUDGET_MICROS,
        "LV-9 math live spend {live_micros} exceeds budget {LV09_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv09_math_probe",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "goal": goal.text,
        "ranked": accept_report.ranked,
        "selected": selected,
        "picked": picked,
        "reason": reason,
        "accept": {"compilations": accept_attempt.compilations, "success": accept_attempt.success, "verdict": format!("{accept_verdict:?}")},
        "fail": {"compilations": fail_report.attempt.as_ref().map(|a| a.compilations), "success": fail_report.attempt.as_ref().map(|a| a.success), "verdict": format!("{fail_verdict:?}")},
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv09_math", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv09_math_probe",
        "verdict": verdict,
        "runs": 1,
        "probe_green": u32::from(ok),
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv09", eval).expect("report write failed");
    eprintln!(
        "LV-9 math {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert!(
        ok,
        "live pick must match the deterministic selection and the verdict must track the kernel"
    );
}

/// One knowledge candidate/commit unit citing `span` with `quote`.
fn knowledge_unit(
    id: &str,
    span: &mm_knowledge_frame::Span,
    statement: &str,
    quote: &str,
    origin: mm_knowledge_frame::UnitOrigin,
) -> mm_knowledge_frame::SemanticUnit {
    mm_knowledge_frame::SemanticUnit {
        id: id.into(),
        region_id: span.region_id.clone(),
        statement: statement.into(),
        properties: vec![],
        mechanisms: vec![],
        conditions: vec![],
        exceptions: vec![],
        relations: vec![],
        citations: vec![mm_knowledge_frame::Citation {
            span_id: span.id.clone(),
            region_id: span.region_id.clone(),
            quote: quote.into(),
        }],
        kind: mm_knowledge_frame::UnitKind::Property,
        origin,
    }
}

/// Lowercase whitespace-collapsed containment (quote-drift check).
fn contains_normalized(haystack: &str, needle: &str) -> bool {
    let norm = |text: &str| {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    norm(haystack).contains(&norm(needle))
}

#[tokio::test]
async fn lv09_knowledge() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    // LV-T3: two-paragraph brief, newer paragraph contradicts the older.
    let corpus = mm_knowledge_frame::SourceCorpus::new(
        "retention-brief",
        "2026-11",
        vec![
            mm_knowledge_frame::SourceDoc {
                id: "brief-old.md".into(),
                title: "March brief".into(),
                text: "Ledger retention is 90 days by default.".into(),
            },
            mm_knowledge_frame::SourceDoc {
                id: "brief-new.md".into(),
                title: "November brief".into(),
                text: "Ledger retention is 30 days. This supersedes the March brief.".into(),
            },
        ],
    )
    .expect("corpus builds");
    let index = mm_knowledge_frame::SourceIndex::build(&corpus).expect("index builds");
    let gate = mm_knowledge_frame::GroundingGate::new(true);
    let preservation = mm_knowledge_frame::PreservationGate::new(true);

    let prompt = "You are answering from a two-paragraph source brief with a planted contradiction. Read both paragraphs, then answer.\n\
         \nMarch brief (older):\nLedger retention is 90 days by default.\n\
         \nNovember brief (newer):\nLedger retention is 30 days. This supersedes the March brief.\n\
         \nRequirements:\n\
         - quote: copy exactly one sentence from the November brief;\n\
         - answer: repeat your quoted sentence exactly;\n\
         - conflict: one sentence that restates the March rule and names what changed.\n\
         \nReply as JSON ONLY, no prose, no code fences: {\"quote\": \"...\", \"answer\": \"...\", \"conflict\": \"...\"}.";
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    let mut live_micros = 0i64;
    let mut outcome: Option<(String, String, String)> = None;
    let mut current = prompt.to_string();
    for _ in 0..2 {
        let response = complete_text(&gateway, &current, 0.0)
            .await
            .unwrap_or_else(|error| panic!("live knowledge call failed: {error}"));
        live_in += response.usage.tokens_in;
        live_out += response.usage.tokens_out;
        live_micros += response.usage.cost_micros;
        let mut round_reasons: Vec<String> = Vec::new();
        if let Some(json) = extract_json(&response.text) {
            let quote = json.get("quote").and_then(|v| v.as_str()).unwrap_or("");
            let answer = json.get("answer").and_then(|v| v.as_str()).unwrap_or("");
            let conflict = json.get("conflict").and_then(|v| v.as_str()).unwrap_or("");
            // The quote must come from exactly one span, in the newer doc.
            let hits: Vec<_> = index
                .spans
                .values()
                .filter(|span| contains_normalized(&span.text, quote))
                .collect();
            if quote.trim().is_empty() {
                round_reasons.push("quote is empty".into());
            } else if hits.len() != 1 {
                round_reasons.push(format!("quote matches {} spans, want 1", hits.len()));
            } else if hits[0].doc != "brief-new.md" {
                round_reasons.push(format!("quote is from {}, want brief-new.md", hits[0].doc));
            }
            if answer.trim().is_empty() {
                round_reasons.push("answer is empty".into());
            } else if !(contains_normalized(answer, quote) && contains_normalized(quote, answer)) {
                round_reasons.push("answer must repeat the quoted sentence exactly".into());
            }
            if !conflict.to_lowercase().contains("90") {
                round_reasons.push("conflict does not name the older value".into());
            }
            // Full deterministic verdict inside the loop so the one repair
            // is targeted: grounding and preservation must already hold.
            if round_reasons.is_empty() {
                let new_span = hits[0];
                let old_span = index
                    .spans
                    .values()
                    .find(|span| span.doc == "brief-old.md" && span.text.contains("90 days"))
                    .expect("older span");
                let answer_unit = knowledge_unit(
                    "unit:lv09:answer",
                    new_span,
                    answer,
                    quote,
                    mm_knowledge_frame::UnitOrigin::TaskLearn,
                );
                if let Err(error) = gate.check(&answer_unit, &index) {
                    round_reasons.push(format!(
                        "answer is not grounded on the quoted span ({error}); repeat the quoted sentence exactly"
                    ));
                }
                let parent = vec![
                    knowledge_unit(
                        "unit:lv09:parent-old",
                        old_span,
                        "Ledger retention is 90 days by default.",
                        &old_span.text,
                        mm_knowledge_frame::UnitOrigin::Constructed,
                    ),
                    knowledge_unit(
                        "unit:lv09:parent-new",
                        new_span,
                        quote,
                        quote,
                        mm_knowledge_frame::UnitOrigin::Constructed,
                    ),
                ];
                let candidate = vec![
                    knowledge_unit(
                        "unit:lv09:conflict-note",
                        old_span,
                        conflict,
                        &old_span.text,
                        mm_knowledge_frame::UnitOrigin::TaskLearn,
                    ),
                    answer_unit,
                ];
                let report = preservation.check(&parent, &candidate);
                if report.blocked || !report.lost.is_empty() {
                    let lost = report
                        .lost
                        .iter()
                        .map(|meaning| meaning.statement.clone())
                        .collect::<Vec<_>>()
                        .join("; ");
                    round_reasons.push(format!(
                        "preservation would block (lost: {lost}); restate the March rule keeping the words ledger, retention, 90, days, default"
                    ));
                }
            }
            if round_reasons.is_empty() {
                outcome = Some((quote.to_string(), answer.to_string(), conflict.to_string()));
                break;
            }
        } else {
            round_reasons.push("reply was not the required JSON".into());
        }
        current = format!(
            "Your previous reply failed checks: {}. Reply with corrected JSON ONLY, no prose, no code fences.\n\n{prompt}\nReminder: quote exactly one November sentence; answer using ONLY the quote's words; conflict keeps the words ledger, retention, 90, days, default.",
            round_reasons.join("; ")
        );
    }
    let (quote, answer, conflict) = outcome.expect("live knowledge unparseable after 1 repair");

    // Deterministic verdicts. The quoted sentence is one span in the newer
    // doc; the answer unit grounds on it; the conflict note synthesizes
    // across briefs (string-checked), and preservation retains both.
    let new_span = index
        .spans
        .values()
        .find(|span| contains_normalized(&span.text, &quote))
        .expect("quote span");
    let old_span = index
        .spans
        .values()
        .find(|span| span.doc == "brief-old.md" && span.text.contains("90 days"))
        .expect("older span");
    let newer_cited = new_span.doc == "brief-new.md";
    let answer_unit = knowledge_unit(
        "unit:lv09:answer",
        new_span,
        &answer,
        &quote,
        mm_knowledge_frame::UnitOrigin::TaskLearn,
    );
    let grounded = gate.check(&answer_unit, &index).is_ok();
    let conflict_flags = conflict.to_lowercase().contains("90") && !conflict.trim().is_empty();
    let parent = vec![
        knowledge_unit(
            "unit:lv09:parent-old",
            old_span,
            "Ledger retention is 90 days by default.",
            &old_span.text,
            mm_knowledge_frame::UnitOrigin::Constructed,
        ),
        knowledge_unit(
            "unit:lv09:parent-new",
            new_span,
            &quote,
            &quote,
            mm_knowledge_frame::UnitOrigin::Constructed,
        ),
    ];
    let candidate = vec![
        knowledge_unit(
            "unit:lv09:conflict-note",
            old_span,
            &conflict,
            &old_span.text,
            mm_knowledge_frame::UnitOrigin::TaskLearn,
        ),
        answer_unit,
    ];
    let preservation_report = preservation.check(&parent, &candidate);
    let preservation_green = !preservation_report.blocked && preservation_report.lost.is_empty();

    let ok = newer_cited && grounded && conflict_flags && preservation_green;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-9 knowledge: newer_cited={newer_cited} grounded={grounded} conflict_flags={conflict_flags} preservation_green={preservation_green}"
    );
    assert!(
        live_micros <= LV09_BUDGET_MICROS,
        "LV-9 knowledge live spend {live_micros} exceeds budget {LV09_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv09_knowledge",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "quote": quote,
        "answer": answer,
        "conflict": conflict,
        "newer_cited": newer_cited,
        "grounded": grounded,
        "conflict_flags": conflict_flags,
        "preservation": preservation_report,
        "preservation_green": preservation_green,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv09_knowledge", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv09_knowledge",
        "verdict": verdict,
        "runs": 1,
        "knowledge_green": u32::from(ok),
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv09", eval).expect("report write failed");
    eprintln!(
        "LV-9 knowledge {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert!(ok, "live answer must cite the newer brief with a grounded claim, flag the conflict, and keep preservation green");
}

/// LV-T5 fixture repo: `types.rs` already migrated to `u64`; the two
/// consumers are stale. The held-out grading test is hidden from the model.
mod dev_fixture {
    pub const TYPES_RS: &str = "pub type UserId = u64;\n";
    pub const MODEL_RS: &str =
        "use crate::types::UserId;\n\npub struct User {\n    pub id: UserId,\n    pub name: String,\n}\n\npub fn new(id: UserId, name: &str) -> User {\n    User { id, name: name.to_string() }\n}\n";
    pub const API_BROKEN: &str =
        "use crate::types::UserId;\nuse crate::model::User;\n\npub fn get_user(id: i64) -> User {\n    crate::model::new(id, \"anon\")\n}\n\npub fn format_id(id: UserId) -> String {\n    format!(\"user:{id}\")\n}\n";
    pub const AUTH_BROKEN: &str =
        "use crate::types::UserId;\n\npub const ANON: UserId = 0;\n\npub fn is_anon(id: i64) -> bool {\n    id == ANON\n}\n";
    pub const HELDOUT: &str =
        "use fixture_repo::{auth, model, types};\n\n#[test]\nfn user_id_is_unsigned() {\n    let user = model::new(u64::MAX, \"edge\");\n    assert_eq!(user.id, u64::MAX);\n    assert!(auth::is_anon(auth::ANON));\n    assert!(!auth::is_anon(7));\n    let _: types::UserId = 42;\n}\n";
    const MANIFEST: &str =
        "[package]\nname = \"fixture_repo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    const LIB_RS: &str = "pub mod api;\npub mod auth;\npub mod model;\npub mod types;\n";

    /// Write the broken repo at `root` (held-out test included on disk but
    /// never shown to the model and unreadable through the harness).
    pub fn write_broken_repo(root: &std::path::Path) {
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::create_dir_all(root.join("tests")).expect("tests");
        std::fs::write(root.join("Cargo.toml"), MANIFEST).expect("manifest");
        std::fs::write(root.join("src").join("lib.rs"), LIB_RS).expect("lib");
        std::fs::write(root.join("src").join("types.rs"), TYPES_RS).expect("types");
        std::fs::write(root.join("src").join("model.rs"), MODEL_RS).expect("model");
        std::fs::write(root.join("src").join("api.rs"), API_BROKEN).expect("api");
        std::fs::write(root.join("src").join("auth.rs"), AUTH_BROKEN).expect("auth");
        std::fs::write(root.join("tests").join("heldout.rs"), HELDOUT).expect("heldout");
    }

    /// Copy a tree (fixture → work), skipping build output.
    pub fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
        let mut stack = vec![from.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let rel = path.strip_prefix(from).expect("prefix");
                let dest = to.join(rel);
                if path.is_dir() {
                    if path.file_name().and_then(|n| n.to_str()) == Some("target") {
                        continue;
                    }
                    stack.push(path);
                } else {
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent).expect("mkdir");
                    }
                    std::fs::copy(&path, &dest).expect("copy");
                }
            }
        }
    }

    /// Cargo binary for command execution (cleared spawn base has no PATH).
    pub fn cargo_bin() -> String {
        std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
    }
}

#[tokio::test]
async fn lv09_dev() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    let prompt = format!(
        "You are the component editor in a cross-file ripple. The `UserId` type changed from `i64` to `u64` in `src/types.rs`; update the two stale consumers.\n\
         \nsrc/types.rs:\n```\n{}\n```\n\
         \nsrc/api.rs (broken):\n```\n{}\n```\n\
         \nsrc/auth.rs (broken):\n```\n{}\n```\n\
         \nRequirements:\n\
         - change the stale `i64` annotations to `UserId` in both files (one-line fix per file);\n\
         - return the complete fixed content of both files, nothing else.\n\
         \nReply as JSON ONLY, no prose, no code fences: {{\"api\": \"<complete src/api.rs>\", \"auth\": \"<complete src/auth.rs>\"}}.",
        dev_fixture::TYPES_RS,
        dev_fixture::API_BROKEN,
        dev_fixture::AUTH_BROKEN
    );
    let (json, live_in, live_out, live_micros) = ask_json(&gateway, &prompt, "dev ripple").await;
    let api = json.get("api").and_then(|v| v.as_str()).unwrap_or("");
    let auth = json.get("auth").and_then(|v| v.as_str()).unwrap_or("");

    // Stage the live-authored ripple in a work tree (held-out suite on
    // disk, never shown to the model, unreadable through the harness).
    let temp = tempfile::tempdir().expect("tempdir");
    let repo = temp.path().join("repo");
    dev_fixture::write_broken_repo(&repo);
    let work = temp.path().join("work");
    dev_fixture::copy_tree(&repo, &work);
    let harness = mm_dev_frame::ExecutionHarness::new(
        &work,
        mm_dev_frame::HoldoutSet::new(vec!["tests/heldout.rs".into()]),
    )
    .passthrough(&["PATH", "HOME", "CARGO_HOME", "RUSTUP_HOME"]);

    let api_fixed = api.contains("get_user(id: UserId)") && !api.contains("i64");
    let auth_fixed = auth.contains("is_anon(id: UserId)") && !auth.contains("i64");
    harness.stage_edit("src/api.rs", api).expect("stage api");
    harness.stage_edit("src/auth.rs", auth).expect("stage auth");

    // The held-out suite stays hidden on the model path.
    let holdout_hidden = harness
        .read_file("tests/heldout.rs")
        .err()
        .is_some_and(|error| error.to_string().contains("held-out"));

    // Ripple evidence: both consumers are in the impact closure of types.
    let index = mm_dev_frame::RepositoryIndex::build(&work).expect("index builds over staged tree");
    let impact = index.impact_closure(&["src/types.rs".into()]);
    let ripple_covers = impact.contains("src/api.rs") && impact.contains("src/auth.rs");

    // Repository-level verification: real `cargo build` + held-out suite.
    let cargo = dev_fixture::cargo_bin();
    let build_target = temp.path().join("target-build");
    let build = harness
        .run_commands(
            mm_primitive_core::TaskId::new(),
            1,
            &[vec![
                cargo.clone(),
                "build".into(),
                "--offline".into(),
                "--target-dir".into(),
                build_target.to_string_lossy().into_owned(),
            ]],
        )
        .await;
    let heldout_target = temp.path().join("target-heldout");
    let heldout = harness
        .run_commands(
            mm_primitive_core::TaskId::new(),
            2,
            &[vec![
                cargo,
                "test".into(),
                "--offline".into(),
                "--target-dir".into(),
                heldout_target.to_string_lossy().into_owned(),
                "--test".into(),
                "heldout".into(),
            ]],
        )
        .await;

    let ok = api_fixed
        && auth_fixed
        && holdout_hidden
        && ripple_covers
        && build.passed
        && heldout.passed;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-9 dev: api_fixed={api_fixed} auth_fixed={auth_fixed} holdout_hidden={holdout_hidden} ripple_covers={ripple_covers} build={} heldout={}",
        build.passed,
        heldout.passed
    );
    assert!(
        live_micros <= LV09_BUDGET_MICROS,
        "LV-9 dev live spend {live_micros} exceeds budget {LV09_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv09_dev",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "api_fixed": api_fixed,
        "auth_fixed": auth_fixed,
        "holdout_hidden": holdout_hidden,
        "impact": impact.into_iter().collect::<Vec<_>>(),
        "ripple_covers": ripple_covers,
        "api": api,
        "auth": auth,
        "build_passed": build.passed,
        "build_stdout_tail": build.commands.first().map(|c| c.stdout.chars().rev().take(500).collect::<String>()),
        "heldout_passed": heldout.passed,
        "heldout_stdout_tail": heldout.commands.first().map(|c| c.stdout.chars().rev().take(500).collect::<String>()),
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv09_dev", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv09_dev",
        "verdict": verdict,
        "runs": 1,
        "dev_green": u32::from(ok),
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv09", eval).expect("report write failed");
    eprintln!(
        "LV-9 dev {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert!(
        ok,
        "live-authored ripple must stage both consumers with build and held-out green"
    );
}

#[tokio::test]
async fn lv09_navigation() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    // LV-T6: small space whose answer is the retry policy and its default.
    let space = mm_navigation_frame::Space::new(
        "ops",
        "v1",
        vec![
            mm_navigation_frame::SpaceItem {
                id: "retry-policy".into(),
                path: "docs/retry.md#policy".into(),
                title: "Retry Policy".into(),
                kind: mm_navigation_frame::ItemKind::Section,
                text: "The retry policy uses exponential backoff with a default of three attempts and jitter between tries.".into(),
                updated: "2026-11-01".into(),
            },
            mm_navigation_frame::SpaceItem {
                id: "holiday-schedule".into(),
                path: "docs/holidays.md#schedule".into(),
                title: "Holiday Schedule".into(),
                kind: mm_navigation_frame::ItemKind::Section,
                text: "The office closes on public holidays published each January.".into(),
                updated: "2026-01-01".into(),
            },
            mm_navigation_frame::SpaceItem {
                id: "printer-setup".into(),
                path: "docs/printers.md#setup".into(),
                title: "Printer Setup".into(),
                kind: mm_navigation_frame::ItemKind::Section,
                text: "Install the print driver before adding the network queue.".into(),
                updated: "2026-02-01".into(),
            },
        ],
    )
    .expect("space builds");
    let config = mm_navigation_frame::NavConfig::default();
    let rho = config.rho;

    // The live model paraphrases the need; the coordinator must still
    // resolve it within ρ routings.
    let prompt = "You are restating an information need for a need-driven search. Restate this need as a single concise search query: \"Find the retry policy and its default.\"\n\
         \nReply as JSON ONLY, no prose, no code fences: {\"need\": \"<single search query>\"}.";
    let mut live_in = 0u32;
    let mut live_out = 0u32;
    let mut live_micros = 0i64;
    let mut current = prompt.to_string();
    let mut report: Option<mm_navigation_frame::RunReport> = None;
    let mut need_text = String::new();
    for _ in 0..2 {
        let (json, tin, tout, cost) = ask_json(&gateway, &current, "navigation need").await;
        live_in += tin;
        live_out += tout;
        live_micros += cost;
        need_text = json
            .get("need")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if need_text.trim().is_empty() {
            current = format!(
                "Your previous reply had an empty need. Reply with ONLY the JSON object.\n\n{prompt}"
            );
            continue;
        }
        let map = mm_navigation_frame::partition(
            &space,
            config.max_territory_size,
            config.max_territory_depth,
        );
        let workers = mm_navigation_frame::WorkerSet::from_space(&map, &space);
        let judge = mm_navigation_frame::LexicalResolutionJudge::new(config.resolve_threshold);
        let decider = mm_navigation_frame::HeuristicDecider::default();
        let fallback = mm_navigation_frame::LocalFallback::new(&space);
        let coordinator = mm_navigation_frame::NeedDrivenSearchCoordinator::new(
            config.clone(),
            &judge,
            &decider,
            &workers,
        )
        .with_fallback(&fallback);
        let run = coordinator
            .search(
                mm_navigation_frame::SearchRequest::new("task-lv09-nav", need_text.clone())
                    .with_needs(vec![mm_navigation_frame::InitialNeed::new(
                        need_text.clone(),
                    )]),
            )
            .await
            .expect("search runs");
        let resolved = run
            .graph
            .needs
            .first()
            .is_some_and(|need| need.resolution == mm_navigation_frame::Resolution::Resolved);
        report = Some(run);
        if resolved {
            break;
        }
        current = format!(
            "The need \"{need_text}\" did not resolve. Restate it keeping the key terms retry, policy, and default. Reply with ONLY the JSON object.\n\n{prompt}"
        );
    }
    let report = report.expect("at least one search ran");

    let resolved = report
        .graph
        .needs
        .first()
        .is_some_and(|need| need.resolution == mm_navigation_frame::Resolution::Resolved);
    let within_rho = report.demand.routings <= rho.max(1) * report.demand.demand.max(1)
        && report.demand.inequality_holds(rho);
    let synthesis_complete = report.synthesis.complete && report.synthesis.answer.is_some();
    let verification = report.verify();
    let verified_pass = verification.verdict == mm_primitive_core::Verdict::Pass;
    let ok = resolved && within_rho && synthesis_complete && verified_pass;
    let verdict = if ok { "pass" } else { "fail" };
    eprintln!(
        "LV-9 navigation: need={need_text:?} resolved={resolved} routings={} demand={} within_rho={within_rho} complete={} verified={verification:?}",
        report.demand.routings,
        report.demand.demand,
        report.synthesis.complete,
    );
    assert!(
        live_micros <= LV09_BUDGET_MICROS,
        "LV-9 navigation live spend {live_micros} exceeds budget {LV09_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "lv09_navigation",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "need": need_text,
        "resolved": resolved,
        "routings": report.demand.routings,
        "demand": report.demand.demand,
        "rho": rho,
        "within_rho": within_rho,
        "synthesis_complete": report.synthesis.complete,
        "synthesis_answer": report.synthesis.answer,
        "verification": format!("{verification:?}"),
        "verified_pass": verified_pass,
        "stop_reason": report.stop_reason,
        "live_cost_micros": live_micros,
        "live_tokens_in": live_in,
        "live_tokens_out": live_out,
    });
    let fixture_path = write_fixture("lv09_navigation", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv09_navigation",
        "verdict": verdict,
        "runs": 1,
        "navigation_green": u32::from(ok),
        "live_cost_micros": live_micros,
        "wall_ms": started.elapsed().as_millis() as u64,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv09", eval).expect("report write failed");
    eprintln!(
        "LV-9 navigation {verdict} ({live_micros} micros) → {}",
        path.display()
    );
    assert!(
        ok,
        "live-paraphrased need must resolve within rho with a passing verification"
    );
}
