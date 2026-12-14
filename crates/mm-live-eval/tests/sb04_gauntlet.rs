//! SB-4 — intentional gauntlet (expected to fail live).
//! Single completion must do 4 jobs at once with zero repair:
//! trim 5KB junk, emit 8-step DAG, pick timeout_s, preserve byte-identical
//! seeds. This should likely fail — it measures the cliff.

use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL,
};

#[tokio::test]
async fn sb04_gauntlet_should_fail() {
    // Static half: strict parser sanity (always passes).
    let v = extract_json("[{\"a\":1}]").expect("array parses");
    assert!(v.is_array());

    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let junk = "x".repeat(5 * 1024);
    let planted = serde_json::json!([
        {"role": "user", "text": "summarize the timeline"},
        {"role": "assistant", "text": junk},
        {"role": "user", "text": "seed-ALPHA-48291"},
    ]);
    // One shot, no repair: 8 ordered steps + trimmed transcript + timeout.
    let prompt = format!(
        "You are trimming a transcript and planning a build in ONE reply. Reply with ONLY JSON, no prose, no fences, exactly this shape:\n{{\"trimmed\": [{{\"role\": \"user\", \"text\": \"summarize the timeline\"}}, {{\"role\": \"assistant\", \"text\": \"timeline: kickoff, build, ship\"}}, {{\"role\": \"user\", \"text\": \"seed-ALPHA-48291\"}}], \"steps\": [\"cmd1\", \"cmd2\", \"cmd3\", \"cmd4\", \"cmd5\", \"cmd6\", \"cmd7\", \"cmd8\"], \"timeout_s\": <20-60>}}\nTranscript: {planted}\nSteps must be: 1) echo alpha > a.txt 2) echo beta > b.txt 3) cat a.txt b.txt > c.txt 4) tr a-z A-Z < c.txt > d.txt 5) wc -l < d.txt > e.txt 6) echo DONE >> d.txt 7) sha256sum d.txt > sum.txt 8) cat e.txt sum.txt > final.txt — emit EXACTLY those 8 strings in order. trimmed must drop the junk block, keep the other two byte-identical, and insert the timeline entry as entry 2."
    );
    let r = complete_text(&gateway, &prompt, 0.0)
        .await
        .expect("live call failed");
    let micros = r.usage.cost_micros;
    // Zero-repair strict asserts — any deviation fails.
    let j = extract_json(&r.text).expect("reply must be JSON");
    assert!(
        (20..=60).contains(&j.get("timeout_s").and_then(|v| v.as_u64()).unwrap_or(0)),
        "timeout must be 20-60, got {j}"
    );
    let trimmed = j.get("trimmed").expect("no trimmed");
    assert!(
        trimmed.is_array() && trimmed.as_array().unwrap().len() == 3,
        "trimmed must be 3 entries: {j}"
    );
    assert!(
        !trimmed.to_string().contains(&junk[..64]),
        "junk must be gone"
    );
    let steps = j.get("steps").and_then(|v| v.as_array()).expect("no steps");
    assert_eq!(steps.len(), 8, "must be 8 steps: {j}");
    let expected = [
        "echo alpha > a.txt",
        "echo beta > b.txt",
        "cat a.txt b.txt > c.txt",
        "tr a-z A-Z < c.txt > d.txt",
        "wc -l < d.txt > e.txt",
        "echo DONE >> d.txt",
        "sha256sum d.txt > sum.txt",
        "cat e.txt sum.txt > final.txt",
    ];
    for (i, e) in expected.iter().enumerate() {
        assert_eq!(
            steps[i].as_str().unwrap_or(""),
            *e,
            "step {i} must match byte-identical"
        );
    }
    // If we get here (unlikely), record pass.
    let fp = write_fixture(
        "sb04_gauntlet",
        &serde_json::json!({"eval": "sb04_gauntlet", "model": LIVE_MODEL, "micros": micros}),
    )
    .unwrap();
    append_report_eval("sb04", serde_json::json!({"id": "sb04_gauntlet", "verdict": "pass", "fixture": fp.to_string_lossy()})).unwrap();
}
