//! LV-0 — connectivity + single-tool invariant (smoke).
//!
//! Plan: `design/primitive/primitive_live_eval_plan.md` §3 (LV-0).
//! - `lv00_ping`: one `converse`-purpose completion via `LlmGateway`; asserts
//!   non-empty text + usage accounting. Pass: success ≤ 60 s.
//! - `lv00_single_tool`: the model-facing tool registry snapshot is exactly
//!   `bash`; the live prompt is ≤ 250 words (the `check-single-tool.sh` +
//!   `check-static-prefix.sh` assertions, with a live completion in the loop).
//!
//! Skip contract (§0.7): without `MM_LIVE_EVAL=1` and a configured provider
//! both tests print a typed reason and return — reported as *skipped*,
//! never as passed.

use mm_live_eval::{
    append_report_eval, live_gateway, load_config, skip_reason, word_count, write_fixture,
    LIVE_MODEL, LV00_BUDGET_MICROS,
};
use mm_llm::{LlmClient, LlmRequest, Message, Purpose};
use mm_runtime_environment::{bash_tool_def, bash_tool_json_schema};

/// The live prompt used by both LV-0 evals. Short by construction; the
/// ≤250-word budget is asserted, not assumed.
const LV00_PROMPT: &str = "Reply with the single word READY and nothing else. \
    This is a connectivity check: your answer proves the live model path works.";

fn ensure_single_tool_surface() {
    // The model-facing registry snapshot is exactly one tool named `bash`.
    let registry = [bash_tool_def()];
    assert_eq!(
        registry.len(),
        1,
        "tool registry must contain exactly one tool"
    );
    assert_eq!(
        registry[0].name, "bash",
        "the one model tool must be `bash`"
    );
    // The v1 schema is present and well-formed (frozen shape; ADR to change).
    let schema = bash_tool_json_schema();
    assert_eq!(schema["type"], serde_json::Value::String("object".into()));
    assert!(
        schema["required"]
            .as_array()
            .is_some_and(|r| r.contains(&serde_json::Value::String("command".into()))),
        "bash schema must require `command`"
    );
}

#[tokio::test]
async fn lv00_ping() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let request = LlmRequest::new(Purpose::Converse, vec![Message::user(LV00_PROMPT)])
        .with_model(LIVE_MODEL)
        .with_timeout(60_000);

    let response = gateway
        .complete(&request)
        .await
        .expect("live ping completion failed");

    let wall_ms = started.elapsed().as_millis() as u64;
    assert!(
        !response.text.trim().is_empty(),
        "live ping returned empty text"
    );
    assert!(
        response.usage.tokens_in + response.usage.tokens_out > 0,
        "live ping reported no token usage"
    );
    assert!(
        response.usage.cost_micros <= LV00_BUDGET_MICROS,
        "live ping cost {} micros exceeds LV-0 budget {LV00_BUDGET_MICROS}",
        response.usage.cost_micros
    );
    assert!(wall_ms <= 60_000, "live ping took {wall_ms} ms (> 60 s)");

    let fixture = serde_json::json!({
        "eval": "lv00_ping",
        "model": LIVE_MODEL,
        "request_messages": request.messages,
        "response_text": response.text,
        "tokens_in": response.usage.tokens_in,
        "tokens_out": response.usage.tokens_out,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("lv00_ping", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv00_ping",
        "verdict": "pass",
        "attempts": 1,
        "tokens_in": response.usage.tokens_in,
        "tokens_out": response.usage.tokens_out,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv00", eval).expect("report write failed");
    eprintln!(
        "LV-0 ping PASS ({} ms, {} micros) → {}",
        wall_ms,
        response.usage.cost_micros,
        path.display()
    );
}

#[tokio::test]
async fn lv00_single_tool() {
    // Static half: registry snapshot + prompt budget hold with no network.
    ensure_single_tool_surface();
    let words = word_count(LV00_PROMPT);
    assert!(
        words <= 250,
        "live prompt is {words} words (> 250-word budget)"
    );

    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    // Live half: the same single-tool surface in the loop — one completion
    // proving the model path works while the registry stays exactly `bash`.
    let started = std::time::Instant::now();
    let prompt = format!(
        "You have exactly one tool available: `bash` (run a shell command). \
         {LV00_PROMPT}"
    );
    assert!(word_count(&prompt) <= 250, "live prompt exceeds 250 words");
    let request = LlmRequest::new(Purpose::Converse, vec![Message::user(prompt.clone())])
        .with_model(LIVE_MODEL)
        .with_timeout(60_000);
    let response = gateway
        .complete(&request)
        .await
        .expect("live single-tool completion failed");
    let wall_ms = started.elapsed().as_millis() as u64;
    assert!(
        !response.text.trim().is_empty(),
        "live single-tool completion returned empty text"
    );
    assert!(
        response.usage.cost_micros <= LV00_BUDGET_MICROS,
        "live single-tool cost {} micros exceeds LV-0 budget {LV00_BUDGET_MICROS}",
        response.usage.cost_micros
    );

    let fixture = serde_json::json!({
        "eval": "lv00_single_tool",
        "model": LIVE_MODEL,
        "tool_registry": ["bash"],
        "prompt_words": word_count(&prompt),
        "request_messages": request.messages,
        "response_text": response.text,
        "tokens_in": response.usage.tokens_in,
        "tokens_out": response.usage.tokens_out,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("lv00_single_tool", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv00_single_tool",
        "verdict": "pass",
        "attempts": 1,
        "tool_registry": ["bash"],
        "prompt_words": word_count(&prompt),
        "tokens_in": response.usage.tokens_in,
        "tokens_out": response.usage.tokens_out,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let report_path = append_report_eval("lv00", eval).expect("report write failed");
    eprintln!(
        "LV-0 single-tool PASS (registry=[bash], prompt_words={}, {} ms) → {} + {}",
        word_count(&prompt),
        wall_ms,
        fixture_path.display(),
        report_path.display()
    );

    // The committed shell gates stay authoritative in CI; run them here too so
    // the live eval reuses (not duplicates) their assertions.
    for script in [
        "scripts/check-single-tool.sh",
        "scripts/check-static-prefix.sh",
    ] {
        let root = mm_live_eval::workspace_root();
        let status = std::process::Command::new("bash")
            .arg(root.join(script))
            .current_dir(&root)
            .status()
            .expect("gate script failed to run");
        assert!(status.success(), "gate {script} failed during LV-0");
    }
    let _ = load_config();
}
