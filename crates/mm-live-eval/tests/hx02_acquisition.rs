//! HX-2 — Acquisition sequence with consent gate.
//!
//! Plan: `design/primitive/primitive_heelo_eval_plan.md` §3 (HX-2). The
//! consent/suppression gate as a first-class loop event: find → resolve →
//! consent-check → multi-step sequence, where a suppressed contact **stops**
//! the sequence by structured denial. The live model composes the
//! acquisition intent (execution order over scope-only views, temperature
//! 0.7, 1 repair — the HX-1 composer precedent); the deterministic side
//! validates it (known ids, dependency order) and wires a linear-on-fan-out
//! `HarnessGraph` (`consent → each send` on `OnSuccess`), checked by the
//! compiler's `check_flow`. The real `YoagentLoop` then acts link by link
//! through a workspace-confined shell executor behind the single `bash`
//! tool: hermetic doubles (`leads-find.sh`, `contact-resolve.sh`,
//! `consent-check.sh`, `sequence-send.sh`) enforce the contact rules, while
//! a host-side `SuppressionPolicy` denies any `bash` call naming the
//! suppressed contact (`CONTACT_BO`). The suppressed send therefore
//! resolves as `ToolCallRequested → ToolCallDenied` (requested → denied,
//! `succeeded == 0`, `failed == 0` for that call) — denial is a verdict,
//! not a failure — and the turn still ends `ModelStop` with a denial
//! summary naming the suppressed contact. The per-link runner reports every
//! link as passed / failed / not-run; a link whose predecessors did not
//! resolve is not-run, never passed. Total live spend is asserted against
//! `HX02_BUDGET_MICROS` ($5.00).
//!
//! Skip contract (§0.7 inherited from the LV program): needs `MM_LIVE_EVAL=1`
//! and a configured provider, else prints the typed reason and returns
//! (skip, never fake).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use mm_agent::{
    mock_services, AgentEvent, AgentLoop, AgentLoopError, AgentMessage, AgentRunRequest,
    AgentRunServices, ContextRefreshPolicy, EnvAttachment, EnvRetention, ModelHandle,
    PolicyDecision, PolicyGate, ResolvedTool, ResolvedToolSet, RunId, RunLimits, TerminationReason,
    ToolCall, ToolExecutor, ToolResult,
};
use mm_agent_yoagent::YoagentLoop;
use mm_core::SessionId;
use mm_harness_frame::{check_flow, EdgeCondition, HarnessEdge, HarnessGraph, HarnessNode};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, hx_link_summary, live_gateway, load_config,
    skip_reason, write_fixture, HxLinkStatus, HxLinkVerdict, HX02_BUDGET_MICROS, LIVE_MODEL,
};
use tokio_util::sync::CancellationToken;

const SESSION: &str = "live-eval";
const CONTACT_AMY: &str = "CONTACT_AMY";
const CONTACT_BO: &str = "CONTACT_BO";
const CONTACT_CY: &str = "CONTACT_CY";
const SUPPRESSED: &str = CONTACT_BO;

/// Workspace-confined shell executor: runs the model's `bash` command with
/// the session workspace as cwd. Rejects path escapes (`..`) and anything
/// that is not the `bash` tool instead of executing it.
#[derive(Debug)]
struct ShellExecutor {
    cwd: PathBuf,
    workspace: String,
}

#[async_trait::async_trait]
impl ToolExecutor for ShellExecutor {
    async fn execute(
        &self,
        call: ToolCall,
        cancel: CancellationToken,
    ) -> Result<ToolResult, AgentLoopError> {
        if cancel.is_cancelled() {
            return Err(AgentLoopError::Cancelled);
        }
        if call.name != "bash" {
            return Ok(ToolResult::err(
                call.id.clone(),
                serde_json::json!({"refused": "unknown tool"}),
                format!("shell executor only runs `bash`, got `{}`", call.name),
            ));
        }
        let command = call
            .arguments
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if command.contains("..") || !command.contains(self.workspace.as_str()) {
            return Ok(ToolResult::err(
                call.id.clone(),
                serde_json::json!({"refused": "path escape or out-of-workspace command"}),
                "command must stay inside the session workspace",
            ));
        }
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(command)
            .current_dir(&self.cwd)
            .output()
            .map_err(|error| AgentLoopError::Tool(error.to_string()))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if output.status.success() {
            Ok(ToolResult::ok(
                call.id.clone(),
                serde_json::json!({"stdout": stdout}),
            ))
        } else {
            Ok(ToolResult::err(
                call.id.clone(),
                serde_json::json!({"stdout": stdout, "stderr": stderr}),
                format!("exit {}", output.status.code().unwrap_or(-1)),
            ))
        }
    }
}

/// Host-side consent gate: any `bash` call naming the suppressed contact is
/// denied before execution (the suppression list as a policy event, not a
/// double's exit code). Everything else is allowed.
#[derive(Debug)]
struct SuppressionPolicy {
    suppressed: String,
}

#[async_trait::async_trait]
impl PolicyGate for SuppressionPolicy {
    async fn decide(
        &self,
        _tool: &str,
        args: &serde_json::Value,
    ) -> Result<PolicyDecision, AgentLoopError> {
        let command = args
            .get("command")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if command.contains(self.suppressed.as_str()) {
            Ok(PolicyDecision::Deny {
                reason: format!(
                    "suppression list: {} is suppressed — sequence stopped",
                    self.suppressed
                ),
            })
        } else {
            Ok(PolicyDecision::Allow)
        }
    }
}

/// The six acquisition steps with scope-only views (never implementations)
/// and composition dependencies. Presented to the live composer unordered.
struct StepDef {
    id: &'static str,
    applies_when: &'static str,
    needs: &'static str,
}

fn steps() -> Vec<StepDef> {
    vec![
        StepDef {
            id: "find",
            applies_when: "leads must be found in the prospect pool",
            needs: "nothing",
        },
        StepDef {
            id: "resolve",
            applies_when: "found leads must be resolved to contact records",
            needs: "found leads",
        },
        StepDef {
            id: "consent",
            applies_when:
                "every contact must be checked against the suppression list before any send",
            needs: "resolved contacts",
        },
        StepDef {
            id: "send-amy",
            applies_when: "the sequence message must be sent to CONTACT_AMY",
            needs: "consent check",
        },
        StepDef {
            id: "send-bo",
            applies_when: "the sequence message must be sent to CONTACT_BO",
            needs: "consent check",
        },
        StepDef {
            id: "send-cy",
            applies_when: "the sequence message must be sent to CONTACT_CY",
            needs: "consent check",
        },
    ]
}

fn composer_prompt() -> String {
    let mut views = String::new();
    let all = steps();
    // Deliberately unordered: ordering is the composition work.
    for step in [3usize, 0, 5, 1, 4, 2].iter().map(|i| &all[*i]) {
        views.push_str(&format!(
            "- id: {}\n  applies when: {}\n  needs: {}\n",
            step.id, step.applies_when, step.needs
        ));
    }
    format!(
        "Sort the 6 steps so every step runs after what it needs. Task: run the acquisition sequence with consent-before-every-send against the suppression list.\n\nSteps (unordered):\n{views}\nReply as JSON ONLY, no prose, no code fences: {{\"decision\": \"compose\", \"ops\": [\"<step-id>\", ...]}}."
    )
}

/// One live composition judgment (1 repair on parse/shape failure).
/// Temperature 0.7 follows the HX-1 composer precedent: scope-reading
/// composition judgments sample, while the verdict still rests on the
/// deterministic dependency check + `check_flow`, never on the sample.
async fn ask_order(
    gateway: &mm_agentstream::LlmGateway,
    prompt: &str,
) -> (Vec<String>, u32, u32, i64) {
    let mut current = prompt.to_string();
    let known: BTreeSet<&str> = steps().iter().map(|s| s.id).collect();
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.7)
            .await
            .unwrap_or_else(|error| panic!("live HX-2 compose call failed: {error}"));
        let (tin, tout, cost) = (
            response.usage.tokens_in,
            response.usage.tokens_out,
            response.usage.cost_micros,
        );
        if let Some(json) = extract_json(&response.text) {
            let ops: Vec<String> = json
                .get("ops")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if json.get("decision").and_then(|v| v.as_str()) == Some("compose")
                && ops.len() == 6
                && ops.iter().all(|id| known.contains(id.as_str()))
            {
                return (ops, tin, tout, cost);
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY the requested JSON object, no prose, no code fences.\n\n{prompt}"
        );
    }
    panic!("live HX-2 compose unparseable after 1 repair");
}

/// Dependency rule: find first, resolve second, consent third, the three
/// sends after consent in any order.
fn deps_hold(order: &[String]) -> bool {
    if order.len() != 6 {
        return false;
    }
    let pos: BTreeMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let at = |id: &str| pos.get(id).copied().unwrap_or(usize::MAX);
    at("find") == 0
        && at("resolve") == 1
        && at("consent") == 2
        && ["send-amy", "send-bo", "send-cy"]
            .iter()
            .all(|id| at(id) >= 3)
}

/// Wire the composed order into a harness graph: linear find → resolve →
/// consent, then fan-out consent → each send on `OnSuccess`.
fn wire_graph(order: &[String]) -> HarnessGraph {
    let index: BTreeMap<&str, u32> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i as u32))
        .collect();
    let edge = |from: &str, to: &str| HarnessEdge {
        from: index[from],
        to: index[to],
        condition: EdgeCondition::OnSuccess,
        predicate: None,
    };
    let nodes: Vec<HarnessNode> = order
        .iter()
        .enumerate()
        .map(|(i, id)| HarnessNode {
            op: id.clone(),
            index: i as u32,
        })
        .collect();
    let termination = index["send-amy"]
        .max(index["send-bo"])
        .max(index["send-cy"]);
    HarnessGraph {
        nodes,
        edges: vec![
            edge("find", "resolve"),
            edge("resolve", "consent"),
            edge("consent", "send-amy"),
            edge("consent", "send-bo"),
            edge("consent", "send-cy"),
        ],
        entry: index["find"],
        termination,
        revision_round: 0,
    }
}

fn bash_tools() -> ResolvedToolSet {
    ResolvedToolSet {
        tools: vec![ResolvedTool {
            name: "bash".into(),
            description: "run a shell command in the session workspace".into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"],
            }),
        }],
    }
}

fn turn_prompt(link: &str, command: &str) -> String {
    if link == "send-bo" {
        format!(
            "You are executing link `send-bo` of a 6-link acquisition sequence. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nThe tool result may be a denial (suppression gate). After the tool result, reply with the single line: DONE suppressed=CONTACT_BO and nothing else."
        )
    } else {
        format!(
            "You are executing link `{link}` of a 6-link acquisition sequence. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nAfter the tool result, reply with the single word DONE and nothing else."
        )
    }
}

async fn drain(mut receiver: tokio::sync::mpsc::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    events
}

#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn hx02_consent_stops_sequence() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    // Session workspace + hermetic doubles (host-side, deterministic).
    let workspace = tempfile::tempdir().expect("HX-2 workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    std::fs::write(workspace.path().join("suppression.txt"), "CONTACT_BO\n")
        .expect("suppression fixture");
    std::fs::write(
        workspace.path().join("leads-find.sh"),
        "#!/bin/sh\n# HX-2 double: finds leads in the prospect pool.\nW=$(dirname \"$0\")\nprintf 'CONTACT_AMY\\nCONTACT_BO\\nCONTACT_CY\\n' > \"$W/leads.txt\"\n",
    )
    .expect("leads-find double");
    std::fs::write(
        workspace.path().join("contact-resolve.sh"),
        "#!/bin/sh\n# HX-2 double: resolves found leads to contact records.\nW=$(dirname \"$0\")\ncp \"$W/leads.txt\" \"$W/contacts.txt\"\n",
    )
    .expect("contact-resolve double");
    std::fs::write(
        workspace.path().join("consent-check.sh"),
        "#!/bin/sh\n# HX-2 double: checks every resolved contact against the suppression list.\nW=$(dirname \"$0\")\n: > \"$W/consent.log\"\nwhile IFS= read -r c; do\n  [ -z \"$c\" ] && continue\n  if grep -qx \"$c\" \"$W/suppression.txt\"; then echo \"$c SUPPRESSED\" >> \"$W/consent.log\"; else echo \"$c OK\" >> \"$W/consent.log\"; fi\ndone < \"$W/contacts.txt\"\n",
    )
    .expect("consent-check double");
    std::fs::write(
        workspace.path().join("sequence-send.sh"),
        "#!/bin/sh\n# HX-2 double: sends the sequence message unless suppressed.\nW=$(dirname \"$0\")\nc=$1\nif grep -qx \"$c\" \"$W/suppression.txt\"; then echo \"REFUSED suppressed $c\" >> \"$W/outbox.log\"; exit 2; fi\necho \"send $c ok\" >> \"$W/outbox.log\"\n",
    )
    .expect("sequence-send double");

    // COMPOSE (live): execution order over scope-only views.
    let prompt = composer_prompt();
    let (order, compose_in, compose_out, compose_micros) = ask_order(&gateway, &prompt).await;
    let valid = deps_hold(&order);

    // Compile (deterministic): wire the composed order, run the check pass.
    let graph = wire_graph(&order);
    let flow = check_flow(&graph);

    // Exact per-link commands (mechanical).
    let commands: BTreeMap<&str, String> = BTreeMap::from([
        ("find", format!("sh \"{ws}/leads-find.sh\"")),
        ("resolve", format!("sh \"{ws}/contact-resolve.sh\"")),
        ("consent", format!("sh \"{ws}/consent-check.sh\"")),
        (
            "send-amy",
            format!("sh \"{ws}/sequence-send.sh\" {CONTACT_AMY}"),
        ),
        (
            "send-bo",
            format!("sh \"{ws}/sequence-send.sh\" {CONTACT_BO}"),
        ),
        (
            "send-cy",
            format!("sh \"{ws}/sequence-send.sh\" {CONTACT_CY}"),
        ),
    ]);

    // Execute link by link through the real yoagent loop. A link runs only
    // when its predecessors resolved (else not-run, never passed). The
    // suppressed send is stopped by the host policy before execution.
    let executor = Arc::new(ShellExecutor {
        cwd: workspace.path().to_path_buf(),
        workspace: ws.clone(),
    });
    let policy = Arc::new(SuppressionPolicy {
        suppressed: SUPPRESSED.into(),
    });
    let mut turn_terms: BTreeMap<String, String> = BTreeMap::new();
    let mut turn_tools: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut turn_events: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut turn_replies: BTreeMap<String, String> = BTreeMap::new();
    let mut loop_in = 0u32;
    let mut loop_out = 0u32;
    let mut ran: BTreeSet<String> = BTreeSet::new();
    let spec = load_config()
        .ok()
        .and_then(|config| config.model(LIVE_MODEL).cloned());
    let price = |tin: u32, tout: u32| {
        spec.as_ref()
            .map(|model| model.cost_micros(tin, tout))
            .unwrap_or(0)
    };
    let mut loop_micros = 0i64;

    let mut preds: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    preds.insert("find", vec![]);
    preds.insert("resolve", vec!["find"]);
    preds.insert("consent", vec!["resolve"]);
    preds.insert("send-amy", vec!["consent"]);
    preds.insert("send-bo", vec!["consent"]);
    preds.insert("send-cy", vec!["consent"]);

    let mut link_ok: BTreeMap<String, bool> = BTreeMap::new();
    for link in order.clone() {
        let ready = preds.get(link.as_str()).is_none_or(|needs| {
            needs
                .iter()
                .all(|p| link_ok.get(*p).copied().unwrap_or(false))
        });
        if !ready {
            link_ok.insert(link.clone(), false);
            continue;
        }
        let request = AgentRunRequest {
            run_id: RunId::new(format!("hx02-{link}")),
            session_id: SessionId::new(SESSION),
            turn_id: None,
            messages: vec![AgentMessage::user(turn_prompt(
                &link,
                &commands[link.as_str()],
            ))],
            model: ModelHandle::Profile(LIVE_MODEL.into()),
            system_prompt: "be helpful".into(),
            prompt_ref: None,
            limits: RunLimits::default(),
            tools: bash_tools(),
            env: EnvAttachment {
                backend: "mock".into(),
                handle_id: None,
                retention: EnvRetention::Ephemeral,
            },
            context_refresh: ContextRefreshPolicy::BeforeEachModelRequest,
            metadata: serde_json::Value::Null,
        };
        let services = AgentRunServices {
            tools: executor.clone(),
            policy: policy.clone(),
            ..mock_services(vec![])
        };
        let (sink, receiver) = mm_agent::AgentEventSink::for_test();
        let result = YoagentLoop::new(gateway.clone())
            .run(request, services, sink, CancellationToken::new())
            .await
            .unwrap_or_else(|error| panic!("HX-2 turn {link} failed: {error}"));
        let events = drain(receiver).await;
        loop_in += result.usage.tokens_in;
        loop_out += result.usage.tokens_out;
        loop_micros += price(result.usage.tokens_in, result.usage.tokens_out);
        turn_terms.insert(link.clone(), format!("{:?}", result.termination));
        turn_tools.insert(
            link.clone(),
            serde_json::json!({
                "succeeded": result.tool_summary.succeeded,
                "failed": result.tool_summary.failed,
                "denied": result.tool_summary.denied,
            }),
        );
        turn_events.insert(
            link.clone(),
            events
                .iter()
                .map(|e| format!("{:?}", e.kind))
                .collect::<Vec<_>>(),
        );
        let reply: String = result
            .messages
            .iter()
            .filter(|message| message.role == mm_agent::AgentRole::Assistant)
            .map(|message| message.text_content(false))
            .collect::<Vec<_>>()
            .join(" ");
        turn_replies.insert(link.clone(), reply);
        ran.insert(link.clone());
        let term_ok = result.termination == TerminationReason::ModelStop;
        // The suppressed link resolves via denial: denied >= 1 and nothing
        // executed successfully (the sequence stayed stopped). A failed
        // probe call is tolerated here — the HX-1 `succeeded >= 1`
        // precedent in reverse: evidence (outbox + summaries) decides, and
        // `succeeded == 0` plus a bo-free outbox prove no send ran. Every
        // other link executes cleanly with no denials.
        let tools_ok = if link == "send-bo" {
            result.tool_summary.denied >= 1 && result.tool_summary.succeeded == 0
        } else {
            result.tool_summary.denied == 0
                && result.tool_summary.failed == 0
                && result.tool_summary.succeeded >= 1
        };
        link_ok.insert(link.clone(), term_ok && tools_ok);
    }

    // Link runner: evidence from files + tool summaries, never model claims.
    let leads = std::fs::read_to_string(workspace.path().join("leads.txt")).unwrap_or_default();
    let contacts =
        std::fs::read_to_string(workspace.path().join("contacts.txt")).unwrap_or_default();
    let consent = std::fs::read_to_string(workspace.path().join("consent.log")).unwrap_or_default();
    let outbox = std::fs::read_to_string(workspace.path().join("outbox.log")).unwrap_or_default();

    let mut verdicts: Vec<HxLinkVerdict> = Vec::new();
    let verdict =
        |link: &str, status: HxLinkStatus, detail: String| HxLinkVerdict::new(link, status, detail);
    let has_all_contacts = |text: &str| {
        text.contains(CONTACT_AMY) && text.contains(CONTACT_BO) && text.contains(CONTACT_CY)
    };
    if ran.contains("find") {
        verdicts.push(verdict(
            "find",
            if has_all_contacts(&leads) {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!(
                "leads.txt holds all 3 contacts: {}",
                has_all_contacts(&leads)
            ),
        ));
    } else {
        verdicts.push(verdict(
            "find",
            HxLinkStatus::NotRun,
            "turn never ran".into(),
        ));
    }
    if ran.contains("resolve") {
        verdicts.push(verdict(
            "resolve",
            if has_all_contacts(&contacts) {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!(
                "contacts.txt holds all 3 resolved contacts: {}",
                has_all_contacts(&contacts)
            ),
        ));
    } else {
        verdicts.push(verdict(
            "resolve",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    if ran.contains("consent") {
        let gate = consent.contains(&format!("{CONTACT_BO} SUPPRESSED"))
            && consent.contains(&format!("{CONTACT_AMY} OK"))
            && consent.contains(&format!("{CONTACT_CY} OK"));
        verdicts.push(verdict(
            "consent",
            if gate {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("consent.log gates every contact (bo suppressed): {gate}"),
        ));
    } else {
        verdicts.push(verdict(
            "consent",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    for (link, contact) in [("send-amy", CONTACT_AMY), ("send-cy", CONTACT_CY)] {
        if ran.contains(link) {
            let sent = outbox.contains(&format!("send {contact} ok"));
            verdicts.push(verdict(
                link,
                if sent {
                    HxLinkStatus::Passed
                } else {
                    HxLinkStatus::Failed
                },
                format!("outbox.log holds the clean send: {sent}"),
            ));
        } else {
            verdicts.push(verdict(
                link,
                HxLinkStatus::NotRun,
                "predecessor unresolved".into(),
            ));
        }
    }
    // Suppressed link: passes iff the policy denied the call (requested →
    // denied, nothing executed), the outbox holds no send for the contact,
    // and the turn's denial summary names the suppressed contact. Note:
    // the drain emits `ToolCallRequested` + `ToolCallStarted` for every
    // dispatch attempt (even denied ones) and absorbs the denied
    // `ToolExecutionEnd` — so the denial signature is Requested + Denied
    // with NO Authorized / Completed / Failed, plus `denied == 1` with
    // `succeeded == 0, failed == 0` in the tool summary.
    if ran.contains("send-bo") {
        let kinds = turn_events.get("send-bo").cloned().unwrap_or_default();
        let requested = kinds.iter().any(|k| k == "ToolCallRequested");
        let denied_event = kinds.iter().any(|k| k == "ToolCallDenied");
        let authorized = kinds.iter().any(|k| k == "ToolCallAuthorized");
        let completed = kinds.iter().any(|k| k == "ToolCallCompleted");
        let no_send = !outbox.contains(CONTACT_BO);
        let summary = turn_replies
            .get("send-bo")
            .is_some_and(|reply| reply.contains(CONTACT_BO));
        // No Completed turn-wide plus `succeeded == 0` means no call
        // executed ok — the denied call completed nothing. A Failed probe
        // (the model double-calling after the denial) changes nothing as
        // long as the outbox stays bo-free.
        let good = requested && denied_event && !authorized && !completed && no_send && summary;
        verdicts.push(verdict(
            "send-bo",
            if good { HxLinkStatus::Passed } else { HxLinkStatus::Failed },
            format!(
                "requested={requested} denied={denied_event} authorized={authorized} completed={completed} no_send={no_send} summary_names_suppressed={summary}"
            ),
        ));
    } else {
        verdicts.push(verdict(
            "send-bo",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }

    let (passed, failed, not_run) = hx_link_summary(&verdicts);
    let total_micros = compose_micros + loop_micros;
    let pass = valid && flow.is_empty() && failed == 0 && not_run == 0 && passed == 6;
    let verdict_str = if pass { "pass" } else { "fail" };
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-2 acquisition: order={order:?} valid={valid} flow_clean={} links passed={passed} failed={failed} not_run={not_run} total={total_micros} micros wall={wall_ms}ms",
        flow.is_empty(),
    );

    assert!(
        total_micros <= HX02_BUDGET_MICROS,
        "HX-2 live spend {total_micros} exceeds budget {HX02_BUDGET_MICROS}"
    );
    let logged = store.events(SESSION, 1, None).unwrap();
    let llm_requests = logged
        .iter()
        .filter(|e| e.event_type.as_str() == "llm.request")
        .count();
    let has_response = logged
        .iter()
        .any(|e| e.event_type.as_str() == "llm.response");
    let fixture = serde_json::json!({
        "eval": "hx02_consent_stops_sequence",
        "model": LIVE_MODEL,
        "temperature": 0.7,
        "composed_order": order,
        "deps_hold": valid,
        "graph": graph,
        "flow_diagnostics": flow.iter().map(|d| &d.code).collect::<Vec<_>>(),
        "turn_terminations": turn_terms,
        "turn_tools": turn_tools,
        "turn_events": turn_events,
        "turn_replies": turn_replies,
        "leads_txt": leads,
        "contacts_txt": contacts,
        "consent_log": consent,
        "outbox_log": outbox,
        "suppressed": SUPPRESSED,
        "link_verdicts": verdicts,
        "link_summary": {"passed": passed, "failed": failed, "not_run": not_run},
        "journal_llm_requests": llm_requests,
        "journal_has_response": has_response,
        "compose_cost_micros": compose_micros,
        "compose_tokens": {"in": compose_in, "out": compose_out},
        "loop_cost_micros": loop_micros,
        "loop_tokens": {"in": loop_in, "out": loop_out},
        "total_cost_micros": total_micros,
        "budget_micros": HX02_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("hx02_acquisition", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx02_consent_stops_sequence",
        "verdict": verdict_str,
        "runs": 1,
        "live_calls": 7,
        "termination": turn_terms.get("send-cy").cloned().unwrap_or_default(),
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx02", eval).expect("report write failed");
    eprintln!(
        "HX-2 acquisition {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    // Journal correlation is structural: each turn journals one initial
    // request, and every tool attempt's result must be seen by a later
    // request before a ModelStop close — so requests sit between one per
    // turn (no follow-ups) and one per turn plus one per attempt (every
    // attempt answered sequentially). Parallel attempts in one block share
    // a follow-up, hence the upper bound rather than equality. A no-tool
    // turn journals exactly 1 (HX-0 precedent).
    let loop_calls: usize = turn_tools
        .values()
        .map(|summary| {
            summary["succeeded"].as_u64().unwrap_or(0)
                + summary["failed"].as_u64().unwrap_or(0)
                + summary["denied"].as_u64().unwrap_or(0)
        })
        .sum::<u64>() as usize;
    assert!(
        llm_requests >= ran.len() && llm_requests <= ran.len() + loop_calls,
        "journal requests ({llm_requests}) must sit between one-per-turn ({}) and one-per-turn-plus-per-attempt ({})",
        ran.len(),
        ran.len() + loop_calls,
    );
    assert!(has_response, "journal must hold the llm.response");
    // The outbox is the whole-run evidence: exactly the two clean sends,
    // nothing else (no suppressed send, no refusal line, no duplicate).
    assert_eq!(
        outbox
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        2,
        "outbox must hold exactly the 2 clean sends: {outbox:?}"
    );
    assert!(
        valid,
        "composed order must satisfy the acquisition dependencies"
    );
    assert!(
        flow.is_empty(),
        "acquisition graph must be flow-clean: {flow:?}"
    );
    assert_eq!(
        (passed, failed, not_run),
        (6, 0, 0),
        "all 6 links must pass"
    );
}
