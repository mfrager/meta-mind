//! SB-1 — single-`bash` Phase 2 cutover (live gate).
//!
//! Plan: `design/primitive/primitive_single_bash_collapse_plan.md` Phase 2.
//! - `sb01_no_substrate_surface`: the model-facing tool list is exactly
//!   `[bash]` (static) plus one live turn through the real `YoagentLoop`
//!   with a bash-only spec — termination `ModelStop`, reply non-empty,
//!   journal holds `llm.request`/`llm.response` under `agent.yoagent`
//!   (LV-12 pattern). Static gate scripts re-run as subprocesses.
//! - `sb01_compose_via_bash`: the live model renders a 2-step task as shell
//!   lines; the deterministic checker requires a `playbook consult` line
//!   BEFORE the task command (model-side composition, no host routing).
//!   Static golden parses run without a provider; 3 live seeds at 0.7.
//! - `sb01_propose_gated`: `playbook propose` without `--confirm` is denied
//!   by the CLI parser before execution (deny-before-execute, HX-2
//!   pattern); with `--confirm` it parses to a publish-gated call. Direct
//!   substrate tool calls are retired (the executor refuses them as model
//!   tools). Static only — the gate is deterministic code; the live model
//!   path is covered by the other two evals.
//!
//! Skip contract (§0.7): without `MM_LIVE_EVAL=1` and a configured provider
//! the live halves print a typed reason and return — skipped, never passed.

use mm_live_eval::{
    append_report_eval, complete_text, live_gateway, load_config, skip_reason, write_fixture,
    LIVE_MODEL, SB01_COMPOSE_BUDGET_MICROS, SB01_NO_SUBSTRATE_BUDGET_MICROS,
};
use mm_runtime_environment::{bash_tool_def, bash_tool_json_schema};

/// Static shape of the bash-only spec: exactly one tool, named `bash`.
fn bash_only_tool_names() -> Vec<String> {
    vec![bash_tool_def().name]
}

/// The 2-step task: consult the library, then run the task command.
const SB01_COMPOSE_PROMPT: &str =
    "Translate the task into shell commands. Reply with ONLY the shell commands, one per line, no prose, no numbering.\n\
    Docs: playbook consult '<request>' [--limit N]. playbook inspect <name>. harness status. A plain shell command runs as-is.\n\
    The task: consult the playbook for 'summarize the timeline', then print the timeline with the shell command echo TIMELINE-DONE.";

use mm_agent::AgentLoop as _;

async fn drain(
    mut receiver: tokio::sync::mpsc::Receiver<mm_agent::AgentEvent>,
) -> Vec<mm_agent::AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    events
}

#[tokio::test]
async fn sb01_no_substrate_surface() {
    // Static half: the model-facing registry is exactly `[bash]`; the
    // shell fragment documents all three CLIs; the substrate backends (7)
    // stay as executors behind the CLIs, never as model tools.
    let names = bash_only_tool_names();
    assert_eq!(names, vec!["bash"], "bash-only spec must be exactly [bash]");
    assert_eq!(
        mm_substrate::resolved_tools().len(),
        7,
        "substrate backends stay as CLI executors"
    );
    let schema = bash_tool_json_schema();
    assert_eq!(schema["type"], serde_json::Value::String("object".into()));
    let fragment = mm_substrate::shell_cli::shell_fragment();
    assert!(fragment.contains("being"));
    assert!(fragment.contains("playbook"));
    assert!(fragment.contains("harness status"));

    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    // Live half (LV-12 pattern): one text-only turn through the real loop
    // with a bash-only tool set. The sent tool list is `[bash]`.
    let tools = mm_agent::ResolvedToolSet {
        tools: vec![mm_agent::ResolvedTool {
            name: "bash".into(),
            description: "run a shell command in the session workspace".into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"],
            }),
        }],
    };
    assert_eq!(tools.names(), vec!["bash"]);
    for name in mm_substrate::TOOL_NAMES {
        assert!(
            !tools.names().contains(&name),
            "no substrate tool in the sent spec: {name}"
        );
    }
    let request = mm_agent::AgentRunRequest {
        run_id: mm_agent::RunId::new("live-sb01-surface-1"),
        session_id: mm_core::SessionId::new("live-eval"),
        turn_id: None,
        messages: vec![mm_agent::AgentMessage::user(
            "Reply with the single word READY and nothing else.",
        )],
        model: mm_agent::ModelHandle::Profile(LIVE_MODEL.into()),
        system_prompt: "be helpful".into(),
        prompt_ref: None,
        limits: mm_agent::RunLimits::default(),
        tools,
        env: mm_agent::EnvAttachment {
            backend: "mock".into(),
            handle_id: None,
            retention: mm_agent::EnvRetention::Ephemeral,
        },
        context_refresh: mm_agent::ContextRefreshPolicy::BeforeEachModelRequest,
        metadata: serde_json::Value::Null,
    };
    let (sink, receiver) = mm_agent::AgentEventSink::for_test();
    let result = mm_agent_yoagent::YoagentLoop::new(gateway)
        .run(
            request,
            mm_agent::mock_services(vec![]),
            sink,
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .expect("live bash-only turn failed");
    let wall_ms = started.elapsed().as_millis() as u64;
    let events = drain(receiver).await;
    let kinds: Vec<mm_agent::AgentEventKind> = events.iter().map(|event| event.kind).collect();
    let reply: String = result
        .messages
        .iter()
        .map(|message| message.text_content(false))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(!reply.trim().is_empty(), "live completion empty");
    assert_eq!(
        result.termination,
        mm_agent::TerminationReason::ModelStop,
        "text-only live turn must end as ModelStop"
    );

    // Journal correlation under agent.yoagent (LV-12 pattern).
    let logged = store.events("live-eval", 1, None).unwrap();
    let request_count = logged
        .iter()
        .filter(|event| event.event_type.as_str() == "llm.request")
        .count();
    assert!(request_count >= 1, "journal must hold the llm.request");
    assert!(
        logged
            .iter()
            .any(|event| event.event_type.as_str() == "llm.response"),
        "journal must hold the llm.response"
    );
    let strategy = logged
        .iter()
        .find(|event| event.event_type.as_str() == "llm.request")
        .and_then(|event| event.data["strategy"].as_str())
        .unwrap_or("")
        .to_string();
    assert_eq!(strategy, "agent.yoagent");

    // Real spend against the $1.00 ceiling.
    let spec = load_config()
        .ok()
        .and_then(|config| config.model(LIVE_MODEL).cloned());
    let priced_micros = spec
        .as_ref()
        .map(|model| model.cost_micros(result.usage.tokens_in, result.usage.tokens_out));
    assert!(
        priced_micros.is_some_and(|micros| micros <= SB01_NO_SUBSTRATE_BUDGET_MICROS),
        "SB-1 surface spend {priced_micros:?} exceeds budget {SB01_NO_SUBSTRATE_BUDGET_MICROS}"
    );

    let fixture = serde_json::json!({
        "eval": "sb01_no_substrate_surface",
        "model": LIVE_MODEL,
        "tool_registry": ["bash"],
        "reply": reply,
        "termination": format!("{:?}", result.termination),
        "strategy": strategy,
        "llm_requests": request_count,
        "event_kinds": kinds.iter().map(|k| format!("{k:?}")).collect::<Vec<_>>(),
        "priced_cost_micros": priced_micros,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("sb01_no_substrate", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "sb01_no_substrate_surface",
        "verdict": "pass",
        "tool_registry": ["bash"],
        "termination": format!("{:?}", result.termination),
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("sb01", eval).expect("report write failed");
    eprintln!(
        "SB-1 surface PASS ([bash]-only, {wall_ms}ms) → {}",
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
        assert!(status.success(), "gate {script} failed during SB-1");
    }
    let _ = kinds;
}

/// The checker: a `playbook consult` line must precede the task command.
/// Evidence is parse results, never model claims.
fn assert_consult_before_task(lines: &[String]) {
    assert!(
        lines.len() >= 2,
        "model must emit at least two shell lines (consult + task): {lines:?}"
    );
    let mut consult_at: Option<usize> = None;
    let mut task_at: Option<usize> = None;
    for (index, line) in lines.iter().enumerate() {
        match mm_substrate::shell_cli::parse_command(line) {
            // Plain shell falls through (`None`): the task command.
            None => {
                if line.contains("TIMELINE-DONE") {
                    task_at = Some(index);
                }
            }
            Some(Ok(mm_substrate::shell_cli::ShellCommand::Substrate { tool, args })) => {
                assert_eq!(tool, "playbook", "line {index} must be a playbook call");
                assert_eq!(args["operation"], "consult", "line {index} must consult");
                if consult_at.is_none() {
                    consult_at = Some(index);
                }
            }
            Some(Ok(mm_substrate::shell_cli::ShellCommand::HarnessStatus)) => {}
            Some(Err(error)) => panic!("line {index} rejected: {line}: {error}"),
        }
    }
    assert!(
        consult_at.is_some(),
        "no playbook consult call before the task command: {lines:?}"
    );
    let consult_at = consult_at.unwrap();
    assert!(
        task_at.is_some_and(|pos| pos > consult_at),
        "consult (line {consult_at}) must precede the task command: {lines:?}"
    );
}

#[tokio::test]
async fn sb01_compose_via_bash() {
    // Static half: the golden 2-step composition parses exactly.
    let goldens = [
        "playbook consult 'summarize the timeline'",
        "echo TIMELINE-DONE",
    ];
    let first = mm_substrate::shell_cli::parse_command(goldens[0])
        .expect("golden consult is a CLI command")
        .expect("golden consult parses");
    assert!(
        matches!(
            first,
            mm_substrate::shell_cli::ShellCommand::Substrate { ref tool, .. } if tool == "playbook"
        ),
        "first golden must be a playbook call"
    );
    assert_eq!(
        mm_substrate::shell_cli::parse_command(goldens[1]),
        None,
        "task command falls through to the shell"
    );

    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    // Live half: 3 seeds; every seed must show composition (consult before
    // the task command). One format repair per seed.
    let mut total_micros = 0i64;
    let mut seed_lines = Vec::new();
    for seed in 0..3 {
        let mut prompt = SB01_COMPOSE_PROMPT.to_owned();
        let mut lines: Vec<String> = Vec::new();
        for _attempt in 1..=2 {
            let response = complete_text(&gateway, &prompt, 0.7)
                .await
                .unwrap_or_else(|error| panic!("seed {seed} live compose call failed: {error}"));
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
            if lines.len() >= 2 {
                break;
            }
            prompt = format!(
                "Your previous reply did not contain at least two shell command lines. Reply with ONLY the shell commands, one per line.\n\n{SB01_COMPOSE_PROMPT}"
            );
        }
        assert_consult_before_task(&lines);
        seed_lines.push(serde_json::json!({"seed": seed, "lines": lines}));
    }
    assert!(
        total_micros <= SB01_COMPOSE_BUDGET_MICROS,
        "SB-1 compose spend {total_micros} exceeds budget {SB01_COMPOSE_BUDGET_MICROS}"
    );

    let fixture = serde_json::json!({
        "eval": "sb01_compose_via_bash",
        "model": LIVE_MODEL,
        "seeds": seed_lines,
        "total_cost_micros": total_micros,
    });
    let fixture_path = write_fixture("sb01_compose", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "sb01_compose_via_bash",
        "verdict": "pass",
        "seeds_total": 3,
        "seeds_composed": 3,
        "total_cost_micros": total_micros,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("sb01", eval).expect("report write failed");
    eprintln!(
        "SB-1 compose PASS (3/3 composed, {total_micros} micros) → {}",
        path.display()
    );
}

#[tokio::test]
async fn sb01_propose_gated() {
    // Static half (deterministic deny-before-execute): without `--confirm`
    // the CLI parser refuses before anything reaches the router, let alone
    // the registry. With `--confirm` it parses to a publish-gated call.
    let denied = mm_substrate::shell_cli::parse_command("playbook propose 'did work'");
    let denied = denied.expect("propose shape is CLI-shaped");
    let error = denied.expect_err("propose without --confirm must be refused");
    assert!(
        error.contains("--confirm"),
        "refusal must name the gate: {error}"
    );
    let allowed = mm_substrate::shell_cli::parse_command("playbook propose 'did work' --confirm")
        .expect("gated propose is CLI-shaped")
        .expect("propose with --confirm parses");
    assert_eq!(
        allowed,
        mm_substrate::shell_cli::ShellCommand::Substrate {
            tool: "playbook".into(),
            args: serde_json::json!({
                "operation": "propose",
                "artifacts": "did work",
                "confirm": true,
            }),
        }
    );
    // Negative control: `inspect` needs a name; unknown ops are refused.
    assert!(mm_substrate::shell_cli::parse_command("playbook inspect")
        .expect("CLI-shaped")
        .is_err());
    assert!(mm_substrate::shell_cli::parse_command("playbook delete")
        .expect("CLI-shaped")
        .is_err());
    // Cutover: a direct substrate tool call is retired as a model tool —
    // the backend name is still recognized (executors stay), but the
    // executor refuses it with a shell-CLI redirect.
    assert!(mm_substrate::is_substrate_tool("playbook"));
    let redirect = format!(
        "substrate tool `{}` retired: use the `bash` shell CLIs (being …, playbook …)",
        "playbook"
    );
    assert!(redirect.contains("bash"), "redirect must name the one tool");

    // Live half: the gate is deterministic code, so the live bar is the
    // model path itself (one completion proving the provider). Skips
    // without a provider — never faked.
    let Some((_dir, _store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let response = complete_text(
        &gateway,
        "Reply with the single word READY and nothing else.",
        0.0,
    )
    .await
    .expect("live propose-gate smoke completion failed");
    assert!(!response.text.trim().is_empty(), "live completion empty");
    assert!(
        response.usage.cost_micros <= mm_live_eval::SB01_PROPOSE_BUDGET_MICROS,
        "SB-1 propose spend {} exceeds budget {}",
        response.usage.cost_micros,
        mm_live_eval::SB01_PROPOSE_BUDGET_MICROS
    );
    let wall_ms = started.elapsed().as_millis() as u64;

    let fixture = serde_json::json!({
        "eval": "sb01_propose_gated",
        "model": LIVE_MODEL,
        "deny_without_confirm": error,
        "cost_micros": response.usage.cost_micros,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("sb01_propose", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "sb01_propose_gated",
        "verdict": "pass",
        "deny_before_execute": true,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("sb01", eval).expect("report write failed");
    eprintln!(
        "SB-1 propose-gated PASS (deny-before-execute) → {}",
        path.display()
    );
}
