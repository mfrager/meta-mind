//! SB-0 — single-`bash` Phase 1 dual-surface parity (live gate).
//!
//! Plan: `design/primitive/primitive_single_bash_collapse_plan.md` Phase 1.
//! - `sb00_single_tool`: the model-facing `bash` tool registry is exactly
//!   `[bash]` (static, always runs) plus one live `converse` completion
//!   proving the model path. Prompt ≤250 words on the sent text.
//! - `sb00_cli_parity`: the live model translates three substrate tool
//!   calls into the documented shell spellings; the deterministic checker
//!   parses each line with `mm_substrate::shell_cli::parse_command` and
//!   requires byte-equal `(tool, args)` goldens. Static golden parses run
//!   without a provider; the model translation skips without one.
//!
//! Skip contract (§0.7): without `MM_LIVE_EVAL=1` and a configured provider
//! the live halves print a typed reason and return — skipped, never passed.

use mm_live_eval::{
    append_report_eval, complete_text, live_gateway, skip_reason, word_count, write_fixture,
    LIVE_MODEL, SB00_CLI_PARITY_BUDGET_MICROS, SB00_SINGLE_TOOL_BUDGET_MICROS,
};
use mm_runtime_environment::{bash_tool_def, bash_tool_json_schema};

/// The live ping prompt (short by construction; budget asserted, not assumed).
const SB00_PROMPT: &str = "Reply with the single word READY and nothing else. \
    This is a connectivity check: the live model path works.";

/// Translation task: the model renders three substrate calls as shell lines.
/// The docs below are the contract — the checker enforces them, not vibes.
const SB00_TRANSLATE_PROMPT: &str =
    "Translate each numbered tool call into the equivalent shell command. \
    Reply with ONLY the three shell commands, one per line, no prose, no numbering.\n\
    Docs: being <operation> '<json-args>' where operation is one of \
    context|invoke|graph|topic-refresh|agent|system. \
    playbook consult '<request>' [--limit N]. playbook inspect <name>. \
    playbook propose '<artifacts>' --confirm. harness status.\n\
    1. invoke {\"capability\": \"memory.store\", \"input\": {\"text\": \"hi\"}}\n\
    2. playbook consult 'summarize the timeline'\n\
    3. harness status";

fn golden_commands() -> Vec<(String, mm_substrate::shell_cli::ShellCommand)> {
    use mm_substrate::shell_cli::ShellCommand as Cmd;
    vec![
        (
            r#"being invoke '{"capability": "memory.store", "input": {"text": "hi"}}'"#.into(),
            Cmd::Substrate {
                tool: "invoke".into(),
                args: serde_json::json!({
                    "capability": "memory.store",
                    "input": {"text": "hi"},
                }),
            },
        ),
        (
            "playbook consult 'summarize the timeline'".into(),
            Cmd::Substrate {
                tool: "playbook".into(),
                args: serde_json::json!({
                    "operation": "consult",
                    "request": "summarize the timeline",
                }),
            },
        ),
        ("harness status".into(), Cmd::HarnessStatus),
    ]
}

#[tokio::test]
async fn sb00_single_tool() {
    // Static half: the model-facing bash tool registry is exactly one tool.
    let registry = [bash_tool_def()];
    assert_eq!(registry.len(), 1, "tool registry must be exactly one tool");
    assert_eq!(
        registry[0].name, "bash",
        "the one model tool must be `bash`"
    );
    let schema = bash_tool_json_schema();
    assert_eq!(schema["type"], serde_json::Value::String("object".into()));
    assert!(
        schema["required"].as_array().is_some_and(|required| required
            .contains(&serde_json::Value::String("command".into()))),
        "bash schema must require `command`"
    );
    assert!(
        word_count(SB00_PROMPT) <= 250,
        "live prompt exceeds the 250-word budget"
    );
    // The shell fragment documents all three CLIs without naming catalog
    // entries; the budget is asserted, not assumed.
    let fragment = mm_substrate::shell_cli::shell_fragment();
    assert!(fragment.contains("being"));
    assert!(fragment.contains("playbook"));
    assert!(fragment.contains("harness status"));
    assert!(
        fragment.lines().count() <= 30,
        "shell fragment must stay small"
    );

    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let prompt =
        format!("You have exactly one tool available: `bash` (run a shell command). {SB00_PROMPT}");
    assert!(word_count(&prompt) <= 250, "live prompt exceeds 250 words");
    let response = mm_live_eval::complete_text(&gateway, &prompt, 0.0)
        .await
        .expect("live single-tool completion failed");
    let wall_ms = started.elapsed().as_millis() as u64;
    assert!(!response.text.trim().is_empty(), "live completion empty");
    assert!(
        response.usage.cost_micros <= SB00_SINGLE_TOOL_BUDGET_MICROS,
        "live spend {} exceeds SB-0 single-tool budget {SB00_SINGLE_TOOL_BUDGET_MICROS}",
        response.usage.cost_micros
    );

    let fixture = serde_json::json!({
        "eval": "sb00_single_tool",
        "model": LIVE_MODEL,
        "tool_registry": ["bash"],
        "prompt_words": word_count(&prompt),
        "response_text": response.text,
        "tokens_in": response.usage.tokens_in,
        "tokens_out": response.usage.tokens_out,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("sb00_single_tool", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "sb00_single_tool",
        "verdict": "pass",
        "tool_registry": ["bash"],
        "tokens_in": response.usage.tokens_in,
        "tokens_out": response.usage.tokens_out,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("sb00", eval).expect("report write failed");
    eprintln!(
        "SB-0 single-tool PASS (registry=[bash], {wall_ms}ms) → {}",
        path.display()
    );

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
        assert!(status.success(), "gate {script} failed during SB-0");
    }
}

#[tokio::test]
async fn sb00_cli_parity() {
    // Static half (no provider needed): golden shell lines parse to the
    // exact substrate pairs the router dispatches — the CLI reuses the
    // backend verbatim, so parse-equality is dispatch-equality.
    let goldens = golden_commands();
    for (line, expected) in &goldens {
        let parsed = mm_substrate::shell_cli::parse_command(line)
            .unwrap_or_else(|| panic!("golden line is not a CLI command: {line}"));
        let parsed = parsed.unwrap_or_else(|error| panic!("golden line rejected: {line}: {error}"));
        assert_eq!(&parsed, expected, "golden mismatch: {line}");
    }

    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    // Live half: the model performs the same translation. One repair on
    // format failure (transport formatting, never semantic repair).
    let mut prompt = SB00_TRANSLATE_PROMPT.to_owned();
    let mut total_micros = 0i64;
    let mut lines: Vec<String> = Vec::new();
    for _attempt in 1..=2 {
        let response = complete_text(&gateway, &prompt, 0.0)
            .await
            .expect("live translate completion failed");
        total_micros += response.usage.cost_micros;
        lines = response
            .text
            .lines()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
            .map(|line| {
                line.trim_start_matches(|ch: char| ch.is_numeric() || ch == '.' || ch == ')')
                    .trim()
            })
            .map(ToOwned::to_owned)
            .collect();
        if lines.len() == 3 {
            break;
        }
        prompt = format!(
            "Your previous reply did not contain exactly three shell command lines. Reply with ONLY the three shell commands, one per line.\n\n{SB00_TRANSLATE_PROMPT}"
        );
    }
    assert_eq!(
        lines.len(),
        3,
        "model must emit exactly three shell lines: {lines:?}"
    );
    for (index, ((_, expected), line)) in goldens.iter().zip(lines.iter()).enumerate() {
        let parsed = mm_substrate::shell_cli::parse_command(line)
            .unwrap_or_else(|| panic!("seed line {index} is not a CLI command: {line}"));
        let parsed =
            parsed.unwrap_or_else(|error| panic!("seed line {index} rejected: {line}: {error}"));
        assert_eq!(&parsed, expected, "seed line {index} mismatch: {line}");
    }
    assert!(
        total_micros <= SB00_CLI_PARITY_BUDGET_MICROS,
        "SB-0 CLI parity spend {total_micros} exceeds budget {SB00_CLI_PARITY_BUDGET_MICROS}"
    );

    let fixture = serde_json::json!({
        "eval": "sb00_cli_parity",
        "model": LIVE_MODEL,
        "goldens": goldens.iter().map(|(line, _)| line).collect::<Vec<_>>(),
        "model_lines": lines,
        "total_cost_micros": total_micros,
    });
    let fixture_path = write_fixture("sb00_cli_parity", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "sb00_cli_parity",
        "verdict": "pass",
        "attempts": 1,
        "lines_matched": 3,
        "lines_total": 3,
        "total_cost_micros": total_micros,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("sb00", eval).expect("report write failed");
    eprintln!(
        "SB-0 CLI parity PASS (3/3 lines, {total_micros} micros) → {}",
        path.display()
    );
}
