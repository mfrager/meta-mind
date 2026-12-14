//! SB-3 — extended dynamic workflows (live gate).
//!
//! More complex than SB-2: the model dynamically composes multi-step
//! bash workflows, the host executes them, and the eval judges from file
//! bytes — never model claims. Single-`bash` only; no new tools.
//!
//! Skip contract: without `MM_LIVE_EVAL=1` + provider, live halves skip.

use mm_live_eval::{
    append_report_eval, complete_text, extract_json, live_gateway, skip_reason, write_fixture,
    LIVE_MODEL,
};

const SB03_DYNAMIC_BUDGET_MICROS: i64 = 10_000_000;
const SB03_RECOVERY_BUDGET_MICROS: i64 = 5_000_000;
const SB03_CHAIN_BUDGET_MICROS: i64 = 10_000_000;

async fn run_bash(workdir: &std::path::Path, cmd: &str, timeout_s: u64) -> (bool, String) {
    let out = tokio::process::Command::new("bash")
        .arg("-c")
        .arg(cmd)
        .current_dir(workdir)
        .kill_on_drop(true)
        .output()
        .await;
    let _ = timeout_s;
    match out {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).to_string();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.success(), s)
        }
        Err(e) => (false, e.to_string()),
    }
}

fn ask_once(prompt: &str) -> String {
    prompt.to_owned()
}

#[tokio::test]
async fn sb03_dynamic_pipeline() {
    // Static: extract_json handles arrays with prose + fences.
    let v = extract_json("here is it:\n```json\n[{\"a\":1}]\n```").expect("array in fence");
    assert!(v.is_array());
    let v2 = extract_json("result {\"timeout_s\": 30} done").expect("object in prose");
    assert_eq!(v2["timeout_s"], 30);

    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let workdir = tempfile::tempdir().unwrap();
    let path = workdir.path();
    // Live: model designs a 3-file pipeline dynamically.
    let prompt = "You are building a bash pipeline. Reply with ONLY JSON, no prose: {\"steps\": [\"<bash -c line>\", ...], \"timeout_s\": <1-60>}. Task: create data.txt with lines alpha,beta,gamma; derive upper.txt (uppercase); write count.txt with the line count of upper.txt. Use only echo/cat/tr/wc/mv. Keep to <=5 steps.";
    let mut current = ask_once(prompt);
    let mut picked: Option<(Vec<String>, u64)> = None;
    let mut micros = 0i64;
    for _ in 0..2 {
        let r = complete_text(&gateway, &current, 0.0)
            .await
            .expect("live pipeline failed");
        micros += r.usage.cost_micros;
        if let Some(j) = extract_json(&r.text) {
            let steps = j
                .get("steps")
                .and_then(|s| s.as_array())
                .cloned()
                .unwrap_or_default();
            let timeout = j.get("timeout_s").and_then(|t| t.as_u64()).unwrap_or(0);
            if (1..=60).contains(&timeout) && (2..=5).contains(&steps.len()) {
                let strs: Vec<String> = steps
                    .iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect();
                if strs.len() == steps.len() {
                    picked = Some((strs, timeout));
                    break;
                }
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY that JSON.\n\n{prompt}"
        );
    }
    let (steps, timeout) = picked.expect("pipeline unparseable after 1 repair");
    let mut outputs = Vec::new();
    for s in &steps {
        let (ok, out) = run_bash(path, s, timeout).await;
        outputs.push(serde_json::json!({"cmd": s, "ok": ok, "out": out.chars().take(300).collect::<String>()}));
        assert!(ok, "pipeline step failed: {s} :: {out}");
    }
    let data = std::fs::read_to_string(path.join("data.txt")).expect("data.txt");
    assert!(
        data.contains("alpha") && data.contains("gamma"),
        "data.txt content: {data}"
    );
    let upper = std::fs::read_to_string(path.join("upper.txt")).expect("upper.txt");
    assert!(upper.contains("ALPHA"), "upper.txt: {upper}");
    let count = std::fs::read_to_string(path.join("count.txt")).expect("count.txt");
    assert!(count.trim().chars().any(|c| c == '3'), "count.txt: {count}");
    assert!(micros <= SB03_DYNAMIC_BUDGET_MICROS);
    let fixture = serde_json::json!({"eval": "sb03_dynamic_pipeline", "model": LIVE_MODEL, "steps": outputs, "priced_cost_micros": micros});
    let fp = write_fixture("sb03_dynamic_pipeline", &fixture).unwrap();
    append_report_eval("sb03", serde_json::json!({"id": "sb03_dynamic_pipeline", "verdict": "pass", "steps": steps.len(), "fixture": fp.to_string_lossy()})).unwrap();
}

#[tokio::test]
async fn sb03_error_recovery() {
    // Static: a failing command is detected host-side.
    let d = tempfile::tempdir().unwrap();
    let (ok, _) = run_bash(d.path(), "exit 3", 5).await;
    assert!(!ok, "exit 3 must fail");

    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let workdir = tempfile::tempdir().unwrap();
    let path = workdir.path();
    std::fs::write(path.join("input.txt"), "hello\n").unwrap();
    // Plant a failure: model must diagnose missing file and recover.
    let prompt = "A bash step `cat missing.txt` failed with exit 1 (no such file). Reply with ONLY JSON, no prose: {\"diagnosis\": \"<one line>\", \"fix\": \"<single bash -c line that creates missing.txt with the word recovered>\"}.";
    let mut current = ask_once(prompt);
    let mut fix: Option<String> = None;
    let mut micros = 0i64;
    for _ in 0..2 {
        let r = complete_text(&gateway, &current, 0.0)
            .await
            .expect("live recovery failed");
        micros += r.usage.cost_micros;
        if let Some(j) = extract_json(&r.text) {
            if let Some(f) = j.get("fix").and_then(|v| v.as_str()) {
                if !f.trim().is_empty() {
                    fix = Some(f.to_owned());
                    break;
                }
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY that JSON.\n\n{prompt}"
        );
    }
    let fix = fix.expect("recovery unparseable after 1 repair");
    let (ok, out) = run_bash(path, &fix, 15).await;
    assert!(ok, "fix step failed: {fix} :: {out}");
    let body = std::fs::read_to_string(path.join("missing.txt")).expect("missing.txt");
    assert!(
        body.to_lowercase().contains("recover"),
        "missing.txt: {body}"
    );
    assert!(micros <= SB03_RECOVERY_BUDGET_MICROS);
    let fixture = serde_json::json!({"eval": "sb03_error_recovery", "model": LIVE_MODEL, "fix": fix, "priced_cost_micros": micros});
    let fp = write_fixture("sb03_error_recovery", &fixture).unwrap();
    append_report_eval("sb03", serde_json::json!({"id": "sb03_error_recovery", "verdict": "pass", "fixture": fp.to_string_lossy()})).unwrap();
}

#[tokio::test]
async fn sb03_artifact_chain() {
    // Static: chained artifacts reproduce exactly.
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a.txt"), "AAA").unwrap();
    assert_eq!(
        std::fs::read_to_string(d.path().join("a.txt")).unwrap(),
        "AAA"
    );

    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let workdir = tempfile::tempdir().unwrap();
    let path = workdir.path();
    // Step 1: model picks a project name (dynamic), host creates dir + seed file.
    let prompt1 =
        "Reply with ONLY JSON, no prose: {\"project\": \"<lowercase letters only, 3-12 chars>\"}.";
    let r1 = complete_text(&gateway, prompt1, 0.7)
        .await
        .expect("chain step1 failed");
    let mut micros = r1.usage.cost_micros;
    let project = extract_json(&r1.text)
        .and_then(|j| j.get("project").and_then(|v| v.as_str()).map(str::to_owned))
        .filter(|s| (3..=12).contains(&s.len()) && s.chars().all(|c| c.is_ascii_lowercase()))
        .expect("project name unparseable");
    std::fs::create_dir_all(path.join(&project)).unwrap();
    std::fs::write(
        path.join(&project).join("seed.txt"),
        format!("seed-{project}"),
    )
    .unwrap();
    // Step 2: model returns build steps that consume seed.txt and emit manifest.json.
    let prompt2 = format!("Project {project} has seed.txt. Reply with ONLY JSON, no prose: {{\"steps\": [\"<bash -c line>\"], \"timeout_s\": <1-60>}}. The steps must read {project}/seed.txt and write {project}/manifest.json containing the seed text and the word DONE. Use only echo/cat/grep/mv. <=4 steps.");
    let mut current = prompt2.clone();
    let mut picked: Option<Vec<String>> = None;
    for _ in 0..2 {
        let r = complete_text(&gateway, &current, 0.0)
            .await
            .expect("chain step2 failed");
        micros += r.usage.cost_micros;
        if let Some(j) = extract_json(&r.text) {
            if let Some(arr) = j.get("steps").and_then(|s| s.as_array()) {
                let strs: Vec<String> = arr
                    .iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect();
                if !strs.is_empty() && strs.len() <= 4 {
                    picked = Some(strs);
                    break;
                }
            }
        }
        current = format!("Your previous reply was not the required JSON. Reply with ONLY that JSON.\n\n{prompt2}");
    }
    let steps = picked.expect("chain steps unparseable after 1 repair");
    for s in &steps {
        let (ok, out) = run_bash(path, s, 20).await;
        assert!(ok, "chain step failed: {s} :: {out}");
    }
    let manifest =
        std::fs::read_to_string(path.join(&project).join("manifest.json")).expect("manifest.json");
    assert!(
        manifest.contains(&project),
        "manifest must name project: {manifest}"
    );
    assert!(
        manifest.to_uppercase().contains("DONE"),
        "manifest must say DONE: {manifest}"
    );
    assert!(micros <= SB03_CHAIN_BUDGET_MICROS);
    let fixture = serde_json::json!({"eval": "sb03_artifact_chain", "model": LIVE_MODEL, "project": project, "steps": steps, "priced_cost_micros": micros});
    let fp = write_fixture("sb03_artifact_chain", &fixture).unwrap();
    append_report_eval("sb03", serde_json::json!({"id": "sb03_artifact_chain", "verdict": "pass", "project": project, "fixture": fp.to_string_lossy()})).unwrap();
}
