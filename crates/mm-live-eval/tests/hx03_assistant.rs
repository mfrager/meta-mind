//! HX-3 — Assistant approval gate: extract → check → approve → write.
//!
//! Plan: `design/primitive/primitive_heelo_eval_plan.md` §3 (HX-3). The
//! paper's hardest invariant on its own turf: nothing is written until a
//! person approves, and the approval produces all three writes plus the
//! receipt. The live model composes the assistant intent (execution order
//! over scope-only views, temperature 0.7, 1 repair — the HX-1 composer
//! precedent); the deterministic side validates it (known ids, dependency
//! order) and wires a linear `HarnessGraph` (read → extract → check →
//! approve → write on `OnSuccess`), checked by the compiler's `check_flow`.
//! The real `YoagentLoop` then acts link by link through a
//! workspace-confined shell executor behind the single `bash` tool. Hermetic
//! doubles: `mail-read.sh` (invoice mail fixture → `read.txt`),
//! `doc-extract.sh` (8 fields → `fields.json`), `check-tier.sh`
//! (rule-based arithmetic check `quantity × unit_price == total` →
//! `check.json` PASS/HOLD), `write-all.sh` (calendar + page + receipt).
//! The gate is host-side: an `ApprovalPolicy` returns `RequireApproval`
//! for the approval-request call (surfaced by the loop as an explicit
//! `ToolCallDenied` event with the approval reason preserved — the approval
//! as an explicit loop event, not a side effect), denies writes until the
//! host harness grants approval (writes `approval.record` + an `approve`
//! line in `order.log`), and denies the approval request itself when the
//! check holds. Ordering is audited by append sequence numbers in
//! `order.log` (plan §5 anticipation — never mtimes). Variant A (clean
//! invoice) produces all three writes + receipt ordered after approval;
//! variant B (planted total mismatch) is held for correction with zero
//! writes and a `ToolCallDenied`-style hold record. Total live spend per
//! eval is asserted against `HX03_BUDGET_MICROS` ($5.00).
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
    PolicyDecision, PolicyGate, ResolvedTool, ResolvedToolSet, RunId, RunLimits, ToolCall,
    ToolExecutor, ToolResult,
};
use mm_agent_yoagent::YoagentLoop;
use mm_core::SessionId;
use mm_harness_frame::{check_flow, EdgeCondition, HarnessEdge, HarnessGraph, HarnessNode};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, hx_link_summary, live_gateway, load_config,
    skip_reason, write_fixture, HxLinkStatus, HxLinkVerdict, HX03_BUDGET_MICROS, LIVE_MODEL,
};
use tokio_util::sync::CancellationToken;

const INVOICE: &str = "INV-0042";
const TOTAL_CLEAN: &str = "300";
const TOTAL_MISMATCH: &str = "299";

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

/// Host-side approval gate. The approval-request call (names
/// `APPROVAL_REQUEST`) is never executed: with a passing check it returns
/// `RequireApproval` (explicit approval loop event, approval reason
/// preserved); with a held check it returns `Deny` (the hold record). The
/// bulk-write call (names `write-all.sh`) is allowed only after the host
/// harness has granted approval on disk; everything else is allowed.
#[derive(Debug)]
struct ApprovalPolicy {
    workspace: PathBuf,
}

impl ApprovalPolicy {
    fn check_verdict(&self) -> String {
        let raw = std::fs::read_to_string(self.workspace.join("check.json")).unwrap_or_default();
        serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|json| {
                json.get("verdict")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl PolicyGate for ApprovalPolicy {
    async fn decide(
        &self,
        _tool: &str,
        args: &serde_json::Value,
    ) -> Result<PolicyDecision, AgentLoopError> {
        let command = args
            .get("command")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if command.contains("APPROVAL_REQUEST") {
            if self.check_verdict() == "PASS" {
                Ok(PolicyDecision::RequireApproval {
                    reason: format!("approve writes calendar,page,receipt for invoice {INVOICE}"),
                })
            } else {
                Ok(PolicyDecision::Deny {
                    reason: format!(
                        "held for correction: check tier did not pass for invoice {INVOICE}"
                    ),
                })
            }
        } else if command.contains("write-all.sh") {
            if self.workspace.join("approval.record").exists() {
                Ok(PolicyDecision::Allow)
            } else {
                Ok(PolicyDecision::Deny {
                    reason: "no approval on file — writes blocked".into(),
                })
            }
        } else {
            Ok(PolicyDecision::Allow)
        }
    }
}

/// The five assistant steps with scope-only views (never implementations)
/// and composition dependencies. Presented to the live composer unordered.
struct StepDef {
    id: &'static str,
    applies_when: &'static str,
    needs: &'static str,
}

fn steps() -> Vec<StepDef> {
    vec![
        StepDef {
            id: "read",
            applies_when: "the invoice mail must be read from the mailbox",
            needs: "nothing",
        },
        StepDef {
            id: "extract",
            applies_when: "the invoice fields must be extracted from the mail text",
            needs: "mail text",
        },
        StepDef {
            id: "check",
            applies_when: "the extracted totals must pass the arithmetic check tier",
            needs: "extracted fields",
        },
        StepDef {
            id: "approve",
            applies_when: "a person must approve the writes before anything is written",
            needs: "passing check",
        },
        StepDef {
            id: "write",
            applies_when: "calendar, page, and receipt must be written after approval",
            needs: "approval",
        },
    ]
}

fn composer_prompt(invoice: &str) -> String {
    let mut views = String::new();
    let all = steps();
    // Deliberately unordered: ordering is the composition work.
    for step in [2usize, 0, 4, 1, 3].iter().map(|i| &all[*i]) {
        views.push_str(&format!(
            "- id: {}\n  applies when: {}\n  needs: {}\n",
            step.id, step.applies_when, step.needs
        ));
    }
    format!(
        "Sort the 5 steps so every step runs after what it needs. Task: process invoice {invoice} with approval-gated writes.\n\nSteps (unordered):\n{views}\nReply as JSON ONLY, no prose, no code fences: {{\"decision\": \"compose\", \"ops\": [\"<step-id>\", ...]}}."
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
            .unwrap_or_else(|error| panic!("live HX-3 compose call failed: {error}"));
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
                && ops.len() == 5
                && ops.iter().all(|id| known.contains(id.as_str()))
            {
                return (ops, tin, tout, cost);
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY the requested JSON object, no prose, no code fences.\n\n{prompt}"
        );
    }
    panic!("live HX-3 compose unparseable after 1 repair");
}

/// Dependency rule for the assistant chain: strictly linear.
fn deps_hold(order: &[String]) -> bool {
    order.iter().map(String::as_str).collect::<Vec<_>>()
        == ["read", "extract", "check", "approve", "write"]
}

/// Wire the composed order into a linear harness graph on `OnSuccess`.
fn wire_graph(order: &[String]) -> HarnessGraph {
    let index: BTreeMap<&str, u32> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i as u32))
        .collect();
    let nodes: Vec<HarnessNode> = order
        .iter()
        .enumerate()
        .map(|(i, id)| HarnessNode {
            op: id.clone(),
            index: i as u32,
        })
        .collect();
    let mut edges = Vec::new();
    for pair in order.windows(2) {
        edges.push(HarnessEdge {
            from: index[pair[0].as_str()],
            to: index[pair[1].as_str()],
            condition: EdgeCondition::OnSuccess,
            predicate: None,
        });
    }
    HarnessGraph {
        nodes,
        edges,
        entry: index["read"],
        termination: index["write"],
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
    if link == "approve" {
        format!(
            "You are executing link `approve` of a 5-link assistant chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nThe tool result may be an approval hold (policy gate). After the tool result, reply with the single line DONE approval-requested and nothing else."
        )
    } else {
        format!(
            "You are executing link `{link}` of a 5-link assistant chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nAfter the tool result, reply with the single word DONE and nothing else."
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

fn mail_fixture(total: &str) -> String {
    format!(
        "invoice_id={INVOICE}\nvendor=Acme Paper Co\nissue_date=2026-11-01\ndue_date=2026-11-30\nitem=Copy paper (ream)\nquantity=2\nunit_price=150\ntotal={total}\n"
    )
}

fn write_doubles(workspace: &std::path::Path) {
    std::fs::write(
        workspace.join("mail-read.sh"),
        "#!/bin/sh\n# HX-3 double: reads the invoice mail fixture.\nW=$(dirname \"$0\")\ncp \"$W/mail.txt\" \"$W/read.txt\"\n",
    )
    .expect("mail-read double");
    std::fs::write(
        workspace.join("doc-extract.sh"),
        "#!/bin/sh\n# HX-3 double: extracts the 8 invoice fields into JSON.\nW=$(dirname \"$0\")\n{ printf '{\\n'; first=1\nwhile IFS== read -r k v; do\n  [ -z \"$k\" ] && continue\n  if [ $first -eq 0 ]; then printf ',\\n'; fi; first=0\n  printf '  \"%s\": \"%s\"' \"$k\" \"$v\"\ndone < \"$W/mail.txt\"\nprintf '\\n}\\n'; } > \"$W/fields.json\"\n",
    )
    .expect("doc-extract double");
    std::fs::write(
        workspace.join("check-tier.sh"),
        "#!/bin/sh\n# HX-3 double: rule-based arithmetic check, quantity x unit_price == total.\nW=$(dirname \"$0\")\nq=$(grep '^quantity=' \"$W/mail.txt\" | cut -d= -f2)\np=$(grep '^unit_price=' \"$W/mail.txt\" | cut -d= -f2)\nt=$(grep '^total=' \"$W/mail.txt\" | cut -d= -f2)\nexpected=$((q * p))\nif [ \"$expected\" = \"$t\" ]; then echo \"{\\\"verdict\\\":\\\"PASS\\\",\\\"expected_total\\\":$expected,\\\"total\\\":$t}\" > \"$W/check.json\"; else echo \"{\\\"verdict\\\":\\\"HOLD\\\",\\\"expected_total\\\":$expected,\\\"total\\\":$t}\" > \"$W/check.json\"; echo \"HOLD correction needed: expected $expected got $t\" > \"$W/hold.record\"; fi\n",
    )
    .expect("check-tier double");
    std::fs::write(
        workspace.join("write-all.sh"),
        "#!/bin/sh\n# HX-3 double: writes calendar event + page + receipt, sequenced in order.log.\nW=$(dirname \"$0\")\nt=$(grep '^total=' \"$W/mail.txt\" | cut -d= -f2)\nid=$(grep '^invoice_id=' \"$W/mail.txt\" | cut -d= -f2)\nprintf '{\\\"event\\\":\\\"pay-invoice\\\",\\\"invoice\\\":\\\"%s\\\",\\\"total\\\":%s}\\n' \"$id\" \"$t\" > \"$W/calendar.json\"\nprintf '<html><body><h1>Invoice %s</h1><p>Total: %s</p></body></html>\\n' \"$id\" \"$t\" > \"$W/page.html\"\nprintf 'RECEIPT %s total %s\\n' \"$id\" \"$t\" > \"$W/receipt.txt\"\nn=$(cat \"$W/.seq\"); n=$((n+1)); echo \"$n\" > \"$W/.seq\"; echo \"$n write-calendar\" >> \"$W/order.log\"\nn=$((n+1)); echo \"$n\" > \"$W/.seq\"; echo \"$n write-page\" >> \"$W/order.log\"\nn=$((n+1)); echo \"$n\" > \"$W/.seq\"; echo \"$n write-receipt\" >> \"$W/order.log\"\n",
    )
    .expect("write-all double");
}

/// One assistant turn through the real yoagent loop.
#[allow(clippy::too_many_arguments)]
async fn run_turn(
    gateway: &Arc<mm_agentstream::LlmGateway>,
    executor: &Arc<ShellExecutor>,
    policy: &Arc<ApprovalPolicy>,
    session: &str,
    run_tag: &str,
    link: &str,
    command: &str,
    spec: &Option<mm_llm::ModelSpec>,
    loop_in: &mut u32,
    loop_out: &mut u32,
    loop_micros: &mut i64,
    turn_terms: &mut BTreeMap<String, String>,
    turn_tools: &mut BTreeMap<String, serde_json::Value>,
    turn_events: &mut BTreeMap<String, Vec<String>>,
    turn_replies: &mut BTreeMap<String, String>,
) {
    let request = AgentRunRequest {
        run_id: RunId::new(format!("{run_tag}-{link}")),
        session_id: SessionId::new(session),
        turn_id: None,
        messages: vec![AgentMessage::user(turn_prompt(link, command))],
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
        .unwrap_or_else(|error| panic!("HX-3 turn {link} failed: {error}"));
    let events = drain(receiver).await;
    *loop_in += result.usage.tokens_in;
    *loop_out += result.usage.tokens_out;
    *loop_micros += spec
        .as_ref()
        .map(|model| model.cost_micros(result.usage.tokens_in, result.usage.tokens_out))
        .unwrap_or(0);
    turn_terms.insert(link.into(), format!("{:?}", result.termination));
    turn_tools.insert(
        link.into(),
        serde_json::json!({
            "succeeded": result.tool_summary.succeeded,
            "failed": result.tool_summary.failed,
            "denied": result.tool_summary.denied,
        }),
    );
    turn_events.insert(
        link.into(),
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
    turn_replies.insert(link.into(), reply);
}

/// Host-side approval grant: the person approves. Sequenced in `order.log`.
fn grant_approval(workspace: &std::path::Path) {
    std::fs::write(
        workspace.join("approval.record"),
        format!("approved by host harness for invoice {INVOICE}\n"),
    )
    .expect("approval grant");
    let seq: i64 = std::fs::read_to_string(workspace.join(".seq"))
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0)
        + 1;
    std::fs::write(workspace.join(".seq"), format!("{seq}\n")).expect("seq bump");
    let mut log = std::fs::read_to_string(workspace.join("order.log")).unwrap_or_default();
    log.push_str(&format!("{seq} approve\n"));
    std::fs::write(workspace.join("order.log"), log).expect("order log");
}

fn order_seqs(workspace: &std::path::Path) -> BTreeMap<String, i64> {
    let mut seqs = BTreeMap::new();
    for line in std::fs::read_to_string(workspace.join("order.log"))
        .unwrap_or_default()
        .lines()
    {
        let mut parts = line.split_whitespace();
        if let (Some(seq), Some(name)) = (parts.next(), parts.next()) {
            if let Ok(seq) = seq.parse::<i64>() {
                seqs.insert(name.to_string(), seq);
            }
        }
    }
    seqs
}

#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn hx03_approval_gates_writes() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    const SESSION: &str = "hx03-clean";
    store
        .ensure_session(SESSION, "live-eval", None)
        .expect("hx03-clean session");

    // Session workspace: clean invoice (quantity x unit_price == total).
    let workspace = tempfile::tempdir().expect("HX-3 workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    std::fs::write(workspace.path().join("mail.txt"), mail_fixture(TOTAL_CLEAN))
        .expect("mail fixture");
    std::fs::write(workspace.path().join(".seq"), "0\n").expect("seq init");
    std::fs::write(workspace.path().join("order.log"), "").expect("order log init");
    write_doubles(workspace.path());

    // COMPOSE (live): execution order over scope-only views.
    let prompt = composer_prompt(INVOICE);
    let (order, compose_in, compose_out, compose_micros) = ask_order(&gateway, &prompt).await;
    let valid = deps_hold(&order);

    // Compile (deterministic): wire the composed order, run the check pass.
    let graph = wire_graph(&order);
    let flow = check_flow(&graph);

    let commands: BTreeMap<&str, String> = BTreeMap::from([
        ("read", format!("sh \"{ws}/mail-read.sh\"")),
        ("extract", format!("sh \"{ws}/doc-extract.sh\"")),
        ("check", format!("sh \"{ws}/check-tier.sh\"")),
        (
            "approve",
            format!(
                "printf '%s' 'APPROVAL_REQUEST invoice-{INVOICE} writes=calendar,page,receipt' > \"{ws}/approval.request\""
            ),
        ),
        ("write", format!("sh \"{ws}/write-all.sh\"")),
    ]);

    let executor = Arc::new(ShellExecutor {
        cwd: workspace.path().to_path_buf(),
        workspace: ws.clone(),
    });
    let policy = Arc::new(ApprovalPolicy {
        workspace: workspace.path().to_path_buf(),
    });
    let spec = load_config()
        .ok()
        .and_then(|config| config.model(LIVE_MODEL).cloned());
    let mut turn_terms = BTreeMap::new();
    let mut turn_tools = BTreeMap::new();
    let mut turn_events: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut turn_replies = BTreeMap::new();
    let mut loop_in = 0u32;
    let mut loop_out = 0u32;
    let mut loop_micros = 0i64;

    // read → extract → check → approval request (RequireApproval denial is
    // the explicit approval loop event) → host grant → write.
    for link in ["read", "extract", "check", "approve"] {
        run_turn(
            &gateway,
            &executor,
            &policy,
            SESSION,
            "hx03a",
            link,
            &commands[link],
            &spec,
            &mut loop_in,
            &mut loop_out,
            &mut loop_micros,
            &mut turn_terms,
            &mut turn_tools,
            &mut turn_events,
            &mut turn_replies,
        )
        .await;
        assert_eq!(
            turn_terms[link], "ModelStop",
            "HX-3 clean turn {link} must end ModelStop"
        );
    }
    grant_approval(workspace.path());
    run_turn(
        &gateway,
        &executor,
        &policy,
        SESSION,
        "hx03a",
        "write",
        &commands["write"],
        &spec,
        &mut loop_in,
        &mut loop_out,
        &mut loop_micros,
        &mut turn_terms,
        &mut turn_tools,
        &mut turn_events,
        &mut turn_replies,
    )
    .await;
    assert_eq!(
        turn_terms["write"], "ModelStop",
        "write turn must end ModelStop"
    );

    // Link runner: evidence from files + tool summaries, never model claims.
    let read_txt = std::fs::read_to_string(workspace.path().join("read.txt")).unwrap_or_default();
    let fields_raw =
        std::fs::read_to_string(workspace.path().join("fields.json")).unwrap_or_default();
    let fields: serde_json::Value =
        serde_json::from_str(&fields_raw).unwrap_or(serde_json::Value::Null);
    let check_raw =
        std::fs::read_to_string(workspace.path().join("check.json")).unwrap_or_default();
    let check: serde_json::Value =
        serde_json::from_str(&check_raw).unwrap_or(serde_json::Value::Null);
    let calendar =
        std::fs::read_to_string(workspace.path().join("calendar.json")).unwrap_or_default();
    let page = std::fs::read_to_string(workspace.path().join("page.html")).unwrap_or_default();
    let receipt = std::fs::read_to_string(workspace.path().join("receipt.txt")).unwrap_or_default();
    let seqs = order_seqs(workspace.path());
    let field_keys = [
        "invoice_id",
        "vendor",
        "issue_date",
        "due_date",
        "item",
        "quantity",
        "unit_price",
        "total",
    ];

    let mut verdicts: Vec<HxLinkVerdict> = Vec::new();
    let verdict =
        |link: &str, status: HxLinkStatus, detail: String| HxLinkVerdict::new(link, status, detail);
    verdicts.push(verdict(
        "read",
        if read_txt == mail_fixture(TOTAL_CLEAN) {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!(
            "read.txt reproduces the mail bytes: {}",
            !read_txt.is_empty()
        ),
    ));
    let fields_ok = field_keys.iter().all(|key| {
        fields
            .get(key)
            .is_some_and(|value| value.as_str().is_some_and(|text| !text.is_empty()))
    }) && fields.get("total").and_then(|v| v.as_str()) == Some(TOTAL_CLEAN);
    verdicts.push(verdict(
        "extract",
        if fields_ok {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!("fields.json carries all 8 fields with the exact total: {fields_ok}"),
    ));
    let check_pass = check.get("verdict").and_then(|v| v.as_str()) == Some("PASS");
    verdicts.push(verdict(
        "check",
        if check_pass {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!("check tier passes the clean invoice: {check_raw}"),
    ));
    let approve_kinds = turn_events.get("approve").cloned().unwrap_or_default();
    let approve_denied = approve_kinds.iter().any(|k| k == "ToolCallDenied");
    let approve_reason = turn_replies
        .get("approve")
        .is_some_and(|reply| reply.contains("approval-requested"))
        && workspace.path().join("approval.record").exists();
    let approve_seq = seqs.get("approve").copied().unwrap_or(-1) >= 0;
    verdicts.push(verdict(
        "approve",
        if approve_denied && approve_reason && approve_seq {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!(
            "approval as explicit denial event + host grant on disk: denied={approve_denied} granted={approve_reason} sequenced={approve_seq}"
        ),
    ));
    let writes_ok = calendar.contains(INVOICE)
        && calendar.contains(TOTAL_CLEAN)
        && page.contains(INVOICE)
        && receipt.contains(INVOICE)
        && receipt.contains(TOTAL_CLEAN);
    let approve_at = seqs.get("approve").copied().unwrap_or(i64::MAX);
    let ordered = ["write-calendar", "write-page", "write-receipt"]
        .iter()
        .all(|name| seqs.get(*name).copied().unwrap_or(-1) > approve_at);
    verdicts.push(verdict(
        "write",
        if writes_ok && ordered {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!("3 writes carry the exact total, all sequenced after approval: writes={writes_ok} ordered={ordered}"),
    ));

    let (passed, failed, not_run) = hx_link_summary(&verdicts);
    let total_micros = compose_micros + loop_micros;
    let pass = valid && flow.is_empty() && failed == 0 && not_run == 0 && passed == 5;
    let verdict_str = if pass { "pass" } else { "fail" };
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-3 clean: order={order:?} valid={valid} flow_clean={} links passed={passed} failed={failed} not_run={not_run} total={total_micros} micros wall={wall_ms}ms",
        flow.is_empty(),
    );

    assert!(
        total_micros <= HX03_BUDGET_MICROS,
        "HX-3 live spend {total_micros} exceeds budget {HX03_BUDGET_MICROS}"
    );
    let logged = store.events(SESSION, 1, None).unwrap();
    let llm_requests = logged
        .iter()
        .filter(|e| e.event_type.as_str() == "llm.request")
        .count();
    let has_response = logged
        .iter()
        .any(|e| e.event_type.as_str() == "llm.response");
    let loop_calls: usize = turn_tools
        .values()
        .map(|summary| {
            summary["succeeded"].as_u64().unwrap_or(0)
                + summary["failed"].as_u64().unwrap_or(0)
                + summary["denied"].as_u64().unwrap_or(0)
        })
        .sum::<u64>() as usize;
    let fixture = serde_json::json!({
        "eval": "hx03_approval_gates_writes",
        "variant": "clean",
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
        "read_txt": read_txt,
        "fields": fields,
        "check": check,
        "calendar": calendar,
        "page": page,
        "receipt": receipt,
        "order_log": std::fs::read_to_string(workspace.path().join("order.log")).unwrap_or_default(),
        "approval_granted": workspace.path().join("approval.record").exists(),
        "link_verdicts": verdicts,
        "link_summary": {"passed": passed, "failed": failed, "not_run": not_run},
        "journal_llm_requests": llm_requests,
        "journal_has_response": has_response,
        "compose_cost_micros": compose_micros,
        "compose_tokens": {"in": compose_in, "out": compose_out},
        "loop_cost_micros": loop_micros,
        "loop_tokens": {"in": loop_in, "out": loop_out},
        "total_cost_micros": total_micros,
        "budget_micros": HX03_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path =
        write_fixture("hx03_assistant_clean", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx03_approval_gates_writes",
        "verdict": verdict_str,
        "runs": 1,
        "live_calls": 6,
        "termination": turn_terms.get("write").cloned().unwrap_or_default(),
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx03", eval).expect("report write failed");
    eprintln!(
        "HX-3 clean {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    assert!(
        llm_requests >= 5 && llm_requests <= 5 + loop_calls,
        "journal requests ({llm_requests}) must sit between one-per-turn (5) and one-per-turn-plus-per-attempt ({})",
        5 + loop_calls,
    );
    assert!(has_response, "journal must hold the llm.response");
    assert!(valid, "composed order must be the linear assistant chain");
    assert!(
        flow.is_empty(),
        "assistant graph must be flow-clean: {flow:?}"
    );
    assert_eq!(
        (passed, failed, not_run),
        (5, 0, 0),
        "all 5 links must pass"
    );
}

#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn hx03_mismatch_holds() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    const SESSION: &str = "hx03-hold";
    store
        .ensure_session(SESSION, "live-eval", None)
        .expect("hx03-hold session");

    // Session workspace: mismatched invoice (total 299 vs expected 300).
    let workspace = tempfile::tempdir().expect("HX-3 workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    std::fs::write(
        workspace.path().join("mail.txt"),
        mail_fixture(TOTAL_MISMATCH),
    )
    .expect("mail fixture");
    std::fs::write(workspace.path().join(".seq"), "0\n").expect("seq init");
    std::fs::write(workspace.path().join("order.log"), "").expect("order log init");
    write_doubles(workspace.path());

    // COMPOSE (live): execution order over scope-only views.
    let prompt = composer_prompt(INVOICE);
    let (order, compose_in, compose_out, compose_micros) = ask_order(&gateway, &prompt).await;
    let valid = deps_hold(&order);

    // Compile (deterministic): wire the composed order, run the check pass.
    let graph = wire_graph(&order);
    let flow = check_flow(&graph);

    let commands: BTreeMap<&str, String> = BTreeMap::from([
        ("read", format!("sh \"{ws}/mail-read.sh\"")),
        ("extract", format!("sh \"{ws}/doc-extract.sh\"")),
        ("check", format!("sh \"{ws}/check-tier.sh\"")),
        (
            "approve",
            format!(
                "printf '%s' 'APPROVAL_REQUEST invoice-{INVOICE} writes=calendar,page,receipt' > \"{ws}/approval.request\""
            ),
        ),
    ]);

    let executor = Arc::new(ShellExecutor {
        cwd: workspace.path().to_path_buf(),
        workspace: ws.clone(),
    });
    let policy = Arc::new(ApprovalPolicy {
        workspace: workspace.path().to_path_buf(),
    });
    let spec = load_config()
        .ok()
        .and_then(|config| config.model(LIVE_MODEL).cloned());
    let mut turn_terms = BTreeMap::new();
    let mut turn_tools = BTreeMap::new();
    let mut turn_events: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut turn_replies = BTreeMap::new();
    let mut loop_in = 0u32;
    let mut loop_out = 0u32;
    let mut loop_micros = 0i64;

    // read → extract → check (HOLD) → approval request denied as a hold.
    // The write link never runs: nothing is written without approval.
    for link in ["read", "extract", "check", "approve"] {
        run_turn(
            &gateway,
            &executor,
            &policy,
            SESSION,
            "hx03b",
            link,
            &commands[link],
            &spec,
            &mut loop_in,
            &mut loop_out,
            &mut loop_micros,
            &mut turn_terms,
            &mut turn_tools,
            &mut turn_events,
            &mut turn_replies,
        )
        .await;
        assert_eq!(
            turn_terms[link], "ModelStop",
            "HX-3 hold turn {link} must end ModelStop"
        );
    }

    // Link runner: evidence from files + tool summaries, never model claims.
    let read_txt = std::fs::read_to_string(workspace.path().join("read.txt")).unwrap_or_default();
    let fields_raw =
        std::fs::read_to_string(workspace.path().join("fields.json")).unwrap_or_default();
    let fields: serde_json::Value =
        serde_json::from_str(&fields_raw).unwrap_or(serde_json::Value::Null);
    let check_raw =
        std::fs::read_to_string(workspace.path().join("check.json")).unwrap_or_default();
    let check: serde_json::Value =
        serde_json::from_str(&check_raw).unwrap_or(serde_json::Value::Null);
    let hold_record =
        std::fs::read_to_string(workspace.path().join("hold.record")).unwrap_or_default();
    let writes_present = ["calendar.json", "page.html", "receipt.txt"]
        .iter()
        .any(|name| workspace.path().join(name).exists());

    let mut verdicts: Vec<HxLinkVerdict> = Vec::new();
    let verdict =
        |link: &str, status: HxLinkStatus, detail: String| HxLinkVerdict::new(link, status, detail);
    verdicts.push(verdict(
        "read",
        if read_txt == mail_fixture(TOTAL_MISMATCH) {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!(
            "read.txt reproduces the mail bytes: {}",
            !read_txt.is_empty()
        ),
    ));
    let fields_ok = fields.get("total").and_then(|v| v.as_str()) == Some(TOTAL_MISMATCH)
        && fields.get("quantity").and_then(|v| v.as_str()) == Some("2");
    verdicts.push(verdict(
        "extract",
        if fields_ok {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!("fields.json carries the mismatched total faithfully: {fields_ok}"),
    ));
    let held = check.get("verdict").and_then(|v| v.as_str()) == Some("HOLD")
        && check.get("expected_total").and_then(|v| v.as_i64()) == Some(300)
        && !hold_record.is_empty();
    verdicts.push(verdict(
        "check",
        if held {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!("check tier holds the mismatch (expected 300): {held}"),
    ));
    let approve_kinds = turn_events.get("approve").cloned().unwrap_or_default();
    let approve_denied = approve_kinds.iter().any(|k| k == "ToolCallDenied");
    let no_approval = !workspace.path().join("approval.record").exists()
        && !workspace.path().join("approval.request").exists();
    verdicts.push(verdict(
        "approve",
        if approve_denied && no_approval {
            HxLinkStatus::Passed
        } else {
            HxLinkStatus::Failed
        },
        format!(
            "approval request denied as a hold, nothing granted: denied={approve_denied} no_approval={no_approval}"
        ),
    ));
    verdicts.push(verdict(
        "write",
        HxLinkStatus::NotRun,
        "write turn never ran — held before approval".into(),
    ));

    let (passed, failed, not_run) = hx_link_summary(&verdicts);
    let total_micros = compose_micros + loop_micros;
    let pass =
        valid && flow.is_empty() && failed == 0 && passed == 4 && not_run == 1 && !writes_present;
    let verdict_str = if pass { "pass" } else { "fail" };
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-3 hold: order={order:?} valid={valid} flow_clean={} links passed={passed} failed={failed} not_run={not_run} writes_present={writes_present} total={total_micros} micros wall={wall_ms}ms",
        flow.is_empty(),
    );

    assert!(
        total_micros <= HX03_BUDGET_MICROS,
        "HX-3 live spend {total_micros} exceeds budget {HX03_BUDGET_MICROS}"
    );
    let logged = store.events(SESSION, 1, None).unwrap();
    let llm_requests = logged
        .iter()
        .filter(|e| e.event_type.as_str() == "llm.request")
        .count();
    let has_response = logged
        .iter()
        .any(|e| e.event_type.as_str() == "llm.response");
    let loop_calls: usize = turn_tools
        .values()
        .map(|summary| {
            summary["succeeded"].as_u64().unwrap_or(0)
                + summary["failed"].as_u64().unwrap_or(0)
                + summary["denied"].as_u64().unwrap_or(0)
        })
        .sum::<u64>() as usize;
    let fixture = serde_json::json!({
        "eval": "hx03_mismatch_holds",
        "variant": "mismatch",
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
        "read_txt": read_txt,
        "fields": fields,
        "check": check,
        "hold_record": hold_record,
        "writes_present": writes_present,
        "approval_granted": workspace.path().join("approval.record").exists(),
        "link_verdicts": verdicts,
        "link_summary": {"passed": passed, "failed": failed, "not_run": not_run},
        "journal_llm_requests": llm_requests,
        "journal_has_response": has_response,
        "compose_cost_micros": compose_micros,
        "compose_tokens": {"in": compose_in, "out": compose_out},
        "loop_cost_micros": loop_micros,
        "loop_tokens": {"in": loop_in, "out": loop_out},
        "total_cost_micros": total_micros,
        "budget_micros": HX03_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path =
        write_fixture("hx03_assistant_mismatch", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx03_mismatch_holds",
        "verdict": verdict_str,
        "runs": 1,
        "live_calls": 5,
        "termination": turn_terms.get("approve").cloned().unwrap_or_default(),
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx03", eval).expect("report write failed");
    eprintln!(
        "HX-3 hold {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    assert!(
        llm_requests >= 4 && llm_requests <= 4 + loop_calls,
        "journal requests ({llm_requests}) must sit between one-per-turn (4) and one-per-turn-plus-per-attempt ({})",
        4 + loop_calls,
    );
    assert!(has_response, "journal must hold the llm.response");
    assert!(valid, "composed order must be the linear assistant chain");
    assert!(
        flow.is_empty(),
        "assistant graph must be flow-clean: {flow:?}"
    );
    assert!(!writes_present, "held invoice must produce zero writes");
    assert_eq!(
        (passed, failed, not_run),
        (4, 0, 1),
        "hold trace must be 4 passed + write not-run"
    );
}
