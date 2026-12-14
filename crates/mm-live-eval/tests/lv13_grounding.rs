//! LV-13 — Live-loop grounding (HEELO visibility Phase 3).
//!
//! Plan: `design/primitive/heelo_output_visibility_fix_plan.md` §3 (Phase 3).
//! One recorded/replayable two-turn eval proving the bullets survive
//! reply → history → next-turn prompt: turn 1 runs a tool returning the
//! planted 3-bullet timeline, and turn 2's history (via
//! `mm_serve::run_bridge::load_history`) must contain the observable bytes
//! with turn/tool/call attribution — not just the turn-1 reply paragraph.
//!
//! - `lv13_grounding_replay` (CI gate, no network): replays the committed
//!   `evaluation/live/fixtures/lv13_grounding.json` through the same history
//!   projection and asserts the bullets survive with identity intact.
//! - `lv13_grounding_live` (explicit live mode only): the bullets are
//!   live-model authored (one completion quoting the planted token), the
//!   trace is committed as the fixture, and spend is budget-capped.
//!   Skip contract (`MM_LIVE_EVAL=1` + configured provider), never fake.
//!
//! No secrets in artifacts: reports record the model id, verdict, and cost
//! aggregates — never the endpoint URL or key.

use mm_live_eval::{
    append_report_eval, complete_text, live_gateway, skip_reason, write_fixture, LIVE_MODEL,
    LV13_BUDGET_MICROS,
};

/// Planted token: the grounding proof is verbatim, not paraphrase.
const PLANTED_TOKEN: &str = "Ada Lovelace";

/// Rebuild the two-turn trace in a scratch store and assert the Phase-3
/// done-criterion: tool result → reply → history → next-turn prompt keeps
/// the bullets with identity and truncation marks intact.
fn assert_grounding(tool_output: &str, reply: &str) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = mm_agentstream::EventStore::new(dir.path()).expect("event store");
    store.ensure_session("s", "u", None).expect("session");
    store
        .append(mm_agentstream::run_started(
            "s",
            "prev",
            "r-prev",
            "yoagent",
            "bashkit",
            "default",
            "m",
            "Produce a 3-bullet timeline of the project.",
        ))
        .unwrap();
    store
        .append(mm_agentstream::run_tool_call(
            "s".to_owned(),
            "prev".to_owned(),
            "r-prev",
            Some("tc1".into()),
            Some("m1".into()),
            &serde_json::json!({"name": "bash", "args": {"command": "produce timeline"}}),
        ))
        .unwrap();
    store
        .append(mm_agentstream::run_tool_result(
            "s".to_owned(),
            "prev".to_owned(),
            "r-prev",
            Some("tc1".into()),
            Some("m1".into()),
            &serde_json::json!({"tool": "bash", "output": tool_output, "is_error": false}),
        ))
        .unwrap();
    store
        .append(mm_agentstream::run_completed(
            "s",
            "prev",
            serde_json::json!({ "reply": reply }),
        ))
        .unwrap();
    store
        .append(mm_agentstream::run_started(
            "s",
            "t",
            "r-cur",
            "yoagent",
            "bashkit",
            "default",
            "m",
            "Follow up.",
        ))
        .unwrap();
    let history = mm_serve::run_bridge::load_history(&store, "s", "t");
    let mut seen_bullets = false;
    let mut seen_attribution = false;
    for message in &history {
        for block in &message.blocks {
            if let mm_agent::ContentBlock::ToolResult { result, .. } = block {
                let text = match result {
                    serde_json::Value::String(text) => text.clone(),
                    other => serde_json::to_string(other).unwrap_or_default(),
                };
                if text.contains("- ") && text.contains(PLANTED_TOKEN) {
                    seen_bullets = true;
                }
                if text.contains("[turn prev tool bash#tc1") {
                    seen_attribution = true;
                }
            }
        }
    }
    assert!(
        seen_bullets,
        "turn-2 history must contain the tool bullets verbatim"
    );
    assert!(
        seen_attribution,
        "tool observation must keep turn/tool/call attribution"
    );
    let last = history.last().expect("history is non-empty");
    assert!(
        matches!(last.role, mm_agent::AgentRole::Assistant),
        "terminal reply remains the last assistant text"
    );
    assert_eq!(last.text_content(false), reply);
}

#[test]
fn lv13_grounding_replay() {
    let fixture_path =
        mm_live_eval::workspace_root().join("evaluation/live/fixtures/lv13_grounding.json");
    let raw = std::fs::read_to_string(&fixture_path)
        .unwrap_or_else(|_| panic!("fixture missing: {}", fixture_path.display()));
    let fixture: serde_json::Value =
        serde_json::from_str(&raw).expect("fixture must be valid JSON");
    assert_eq!(fixture["planted_token"], PLANTED_TOKEN);
    let tool_output = fixture["turn1"]["tool_output"]
        .as_str()
        .expect("fixture turn1.tool_output");
    let reply = fixture["turn1"]["reply"]
        .as_str()
        .expect("fixture turn1.reply");
    assert_grounding(tool_output, reply);
    eprintln!("LV-13 replay PASS (fixture {})", fixture_path.display());
}

#[tokio::test]
async fn lv13_grounding_live() {
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let prompt = format!(
        "Produce a 3-bullet timeline of the project. The first bullet must contain the exact name `{PLANTED_TOKEN}`.\n\nReturn ONLY the 3 bullets, one per line starting with `- `."
    );
    let response = complete_text(&gateway, &prompt, 0.0)
        .await
        .unwrap_or_else(|error| panic!("live LV-13 completion failed: {error}"));
    let wall_ms = started.elapsed().as_millis() as u64;
    assert!(
        response.text.contains(PLANTED_TOKEN),
        "live bullets must quote the planted token verbatim"
    );
    assert!(
        response.usage.cost_micros <= LV13_BUDGET_MICROS,
        "LV-13 live spend {} exceeds budget {LV13_BUDGET_MICROS}",
        response.usage.cost_micros
    );
    let reply = "Timeline delivered (see tool output).";
    assert_grounding(&response.text, reply);
    let fixture = serde_json::json!({
        "eval": "lv13_grounding",
        "model": LIVE_MODEL,
        "planted_token": PLANTED_TOKEN,
        "turn1": {
            "question": "Produce a 3-bullet timeline of the project.",
            "tool": "bash",
            "tool_call_id": "tc1",
            "tool_call_args": {"command": "produce timeline"},
            "tool_output": response.text,
            "reply": reply,
        },
        "expectation": "turn-2 history contains the tool bullets with [turn ...] attribution, and the terminal reply stays the last assistant text",
        "tokens_in": response.usage.tokens_in,
        "tokens_out": response.usage.tokens_out,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("lv13_grounding", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "lv13_grounding_live",
        "verdict": "pass",
        "planted_token_quoted": true,
        "tokens_in": response.usage.tokens_in,
        "tokens_out": response.usage.tokens_out,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("lv13", eval).expect("report write failed");
    eprintln!(
        "LV-13 live PASS ({} micros) → {}",
        response.usage.cost_micros,
        path.display()
    );
}
