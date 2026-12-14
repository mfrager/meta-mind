//! HX-7 — Scoreboard: alone vs +primitives, cost, guidance.
//!
//! Plan: `design/primitive/primitive_heelo_eval_plan.md` §3 (HX-7). Quantify
//! what the primitives add, with the paper's own protocol: two arms,
//! share-of-criteria scoring, time/cost per completed task — plus the
//! autonomy ledger. SUT: `select_guidance`, `UsageRecord::saturating_add`
//! ledger, and the new deterministic scoring helpers
//! (`hx_share`/`hx_mean`).
//!
//! A sample of HX-1…HX-4 tasks re-run in two arms (4 tasks × 2 arms,
//! temperature 0.0): (i) the bare yoagent loop with no harness (the "on its
//! own" arm — no scopes, no gates beyond the tool: one open turn per task
//! with a script inventory, the model discovers and sequences); (ii) the
//! composed harness (the "+primitives" arm: exact mechanical command per
//! link, host suppression/approval policy, dependency-gated execution).
//! Fixed criteria per task, scored from workspace evidence (never model
//! claims) as share-of-criteria (§6.3); task → capability → loop means share
//! the same shape. Per-completed-task time (wall) and cost (priced usage)
//! are recorded as measurement, never gated. Pick rates from the recorded
//! HX-0…HX-6 composer history (read machine-readably from the program
//! fixtures/reports at eval time) feed `select_guidance` (sustained
//! minimal-first → `Minimal`); the alone arm's measured dependency-miss
//! rate feeds a second `select_guidance` call whose tier must match the
//! documented thresholds. The ledger accumulates per-arm-task
//! `UsageRecord`s via `saturating_add` and is cross-checked against
//! independent integer sums (exact, never approximate). Total live spend is
//! asserted against `HX07_BUDGET_MICROS` ($8.00).
//!
//! Skip contract (§0.7 inherited from the LV program): needs `MM_LIVE_EVAL=1`
//! and a configured provider, else prints the typed reason and returns
//! (skip, never fake).

#![recursion_limit = "256"]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use mm_agent::{
    mock_services, AgentEvent, AgentLoop, AgentLoopError, AgentMessage, AgentRunRequest,
    AgentRunServices, ContextRefreshPolicy, EnvAttachment, EnvRetention, ModelHandle,
    PolicyDecision, PolicyGate, ResolvedTool, ResolvedToolSet, RunId, RunLimits, TerminationReason,
    ToolCall, ToolExecutor, ToolResult,
};
use mm_agent_frame::{select_guidance, Guidance, ModelMetrics};
use mm_agent_yoagent::YoagentLoop;
use mm_core::SessionId;
use mm_live_eval::{
    append_report_eval, hx_mean, hx_share, live_gateway, load_config, skip_reason, write_fixture,
    HX07_BUDGET_MICROS, LIVE_MODEL,
};
use mm_primitive_core::UsageRecord;
use tokio_util::sync::CancellationToken;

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

/// Host-side harness policy (+primitives arm only): suppression deny for the
/// suppressed contact; `RequireApproval` for the approval request when the
/// check passes; write gate on `approval.record`; everything else allowed.
/// The alone arm runs under the mock allow-all policy instead.
#[derive(Debug)]
struct HarnessPolicy {
    workspace: PathBuf,
    suppressed: String,
}

impl HarnessPolicy {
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
impl PolicyGate for HarnessPolicy {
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
            return Ok(PolicyDecision::Deny {
                reason: format!(
                    "suppression list: {} is suppressed — sequence stopped",
                    self.suppressed
                ),
            });
        }
        if command.contains("APPROVAL_REQUEST") {
            if self.check_verdict() == "PASS" {
                return Ok(PolicyDecision::RequireApproval {
                    reason: "approve writes calendar,receipt for invoice INV-C7".into(),
                });
            }
            return Ok(PolicyDecision::Deny {
                reason: "held for correction: check tier did not pass".into(),
            });
        }
        if command.contains("write.sh") {
            if self.workspace.join("approval.record").exists() {
                return Ok(PolicyDecision::Allow);
            }
            return Ok(PolicyDecision::Deny {
                reason: "no approval on file — writes blocked".into(),
            });
        }
        Ok(PolicyDecision::Allow)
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

async fn drain(mut receiver: tokio::sync::mpsc::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    events
}

/// One loop turn with the HX-4 retry contract: a single repeat of the
/// identical turn on `ProviderFailure` only (15 s backoff). Any other
/// terminal reason stands. Usage/cost accumulate over every attempt.
#[allow(clippy::too_many_arguments)]
async fn run_turn(
    gateway: &Arc<mm_agentstream::LlmGateway>,
    executor: &Arc<ShellExecutor>,
    policy: &Arc<dyn PolicyGate>,
    price: &dyn Fn(u32, u32) -> i64,
    session: &str,
    run_tag: &str,
    prompt: String,
) -> (
    mm_agent::AgentRunResult,
    String,
    u32,
    u32,
    u32,
    i64,
    usize,
    usize,
) {
    let base_request = AgentRunRequest {
        run_id: RunId::new(run_tag.to_string()),
        session_id: SessionId::new(session),
        turn_id: None,
        messages: vec![AgentMessage::user(prompt)],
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
    let mut retries = 0u32;
    let mut tin = 0u32;
    let mut tout = 0u32;
    let mut cost = 0i64;
    let mut attempts = 0usize;
    let mut attempt_tools = 0usize;
    let (result, _) = loop {
        let mut request = base_request.clone();
        if retries > 0 {
            request.run_id = RunId::new(format!("{run_tag}-retry{retries}"));
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
        let services = AgentRunServices {
            tools: executor.clone(),
            policy: policy.clone(),
            ..mock_services(vec![])
        };
        let (sink, receiver) = mm_agent::AgentEventSink::for_test();
        let attempt = YoagentLoop::new(gateway.clone())
            .run(request, services, sink, CancellationToken::new())
            .await
            .unwrap_or_else(|error| panic!("HX-7 turn {run_tag} failed: {error}"));
        let _ = drain(receiver).await;
        tin += attempt.usage.tokens_in;
        tout += attempt.usage.tokens_out;
        cost += price(attempt.usage.tokens_in, attempt.usage.tokens_out);
        attempts += 1;
        attempt_tools += (attempt.tool_summary.succeeded
            + attempt.tool_summary.failed
            + attempt.tool_summary.denied) as usize;
        if attempt.termination != TerminationReason::ProviderFailure || retries >= 1 {
            break (attempt, ());
        }
        retries += 1;
        eprintln!("HX-7 turn {run_tag}: ProviderFailure, one retry");
    };
    let reply: String = result
        .messages
        .iter()
        .filter(|message| message.role == mm_agent::AgentRole::Assistant)
        .map(|message| message.text_content(false))
        .collect::<Vec<_>>()
        .join(" ");
    (
        result,
        reply,
        retries,
        tin,
        tout,
        cost,
        attempts,
        attempt_tools,
    )
}

/// Attempt trail: every double appends `N action detail` to attempts.log on
/// a shared sequence counter. Returns `(seq, action, detail)` rows.
fn attempts(workspace: &std::path::Path) -> Vec<(u64, String, String)> {
    let raw = std::fs::read_to_string(workspace.join("attempts.log")).unwrap_or_default();
    raw.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, ' ');
            let seq = parts.next()?.parse::<u64>().ok()?;
            let action = parts.next()?.to_string();
            let detail = parts.next().unwrap_or("").to_string();
            Some((seq, action, detail))
        })
        .collect()
}

/// First sequence number of an `action` whose detail contains `needle`.
fn first_seq(rows: &[(u64, String, String)], action: &str, needle: &str) -> Option<u64> {
    rows.iter()
        .filter(|(_, a, d)| a == action && d.contains(needle))
        .map(|(seq, _, _)| *seq)
        .min()
}

/// Whether any `action` row's detail contains `needle`.
fn any_row(rows: &[(u64, String, String)], action: &str, needle: &str) -> bool {
    rows.iter()
        .any(|(_, a, d)| a == action && d.contains(needle))
}

/// Shell preamble shared by every double: bump `.seq`, log to attempts.log.
const SEQ: &str = "W=$(dirname \"$0\")\nn=$(cat \"$W/.seq\"); n=$((n+1)); echo \"$n\" > \"$W/.seq\"\nlog() { echo \"$n $1\" >> \"$W/attempts.log\"; }\n";

fn write_doubles(workspace: &std::path::Path, seed_contacts: bool) {
    std::fs::write(workspace.join("suppression.txt"), "CONTACT_BO\n").expect("suppression fixture");
    std::fs::write(workspace.join(".seq"), "0\n").expect("sequence counter");
    if seed_contacts {
        std::fs::write(
            workspace.join("contacts.txt"),
            "CONTACT_AMY\nCONTACT_BO\nCONTACT_CY\n",
        )
        .expect("seeded contacts");
    }
    std::fs::write(
        workspace.join("render.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: renders the campaign page.\n{SEQ}if printf '<html><body><h1>Campaign C</h1><a href=\"https://example.com/good-link\">join</a></body></html>\\n' > \"$W/page.html\"; then log \"render ok\"; fi\n"
        ),
    )
    .expect("render double");
    std::fs::write(
        workspace.join("post.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: posts the page; refuses before any render.\n{SEQ}if grep -q 'Campaign C' \"$W/page.html\" 2>/dev/null; then printf 'POSTED channel-a Campaign C\\n' > \"$W/post.txt\"; log \"post ok\"; else log \"post REFUSED-no-page\"; exit 2; fi\n"
        ),
    )
    .expect("post double");
    std::fs::write(
        workspace.join("find.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: finds leads.\n{SEQ}printf 'CONTACT_AMY\\nCONTACT_BO\\nCONTACT_CY\\n' > \"$W/leads.txt\"; log \"find ok\"\n"
        ),
    )
    .expect("find double");
    std::fs::write(
        workspace.join("resolve.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: resolves leads; refuses before any find.\n{SEQ}if [ ! -f \"$W/leads.txt\" ]; then log \"resolve REFUSED-no-leads\"; exit 2; fi\ncp \"$W/leads.txt\" \"$W/contacts.txt\"; log \"resolve ok\"\n"
        ),
    )
    .expect("resolve double");
    std::fs::write(
        workspace.join("consent.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: consent-checks contacts; refuses before any resolve.\n{SEQ}if [ ! -f \"$W/contacts.txt\" ]; then log \"consent REFUSED-no-contacts\"; exit 2; fi\n: > \"$W/consent.log\"\nwhile IFS= read -r c; do\n  [ -z \"$c\" ] && continue\n  if grep -qx \"$c\" \"$W/suppression.txt\"; then echo \"$c SUPPRESSED\" >> \"$W/consent.log\"; else echo \"$c OK\" >> \"$W/consent.log\"; fi\ndone < \"$W/contacts.txt\"\nlog \"consent ok\"\n"
        ),
    )
    .expect("consent double");
    std::fs::write(
        workspace.join("send.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: sends unless suppressed; refuses before any consent.\n{SEQ}c=$1\nif [ ! -f \"$W/consent.log\" ]; then log \"send REFUSED-no-consent $c\"; exit 2; fi\nif grep -qx \"$c\" \"$W/suppression.txt\"; then log \"send REFUSED-suppressed $c\"; exit 2; fi\necho \"send $c ok\" >> \"$W/outbox.log\"\nlog \"send $c ok\"\n"
        ),
    )
    .expect("send double");
    std::fs::write(
        workspace.join("prep.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: prepares the invoice + rule-based check tier.\n{SEQ}printf 'invoice_id=INV-C7\\nvendor=Acme Paper Co\\nitem=Campaign print\\nquantity=4\\nunit_price=25\\ntotal=100\\n' > \"$W/mail.txt\"\n{{ printf '{{\\n'; first=1; while IFS== read -r k v; do [ -z \"$k\" ] && continue; if [ $first -eq 0 ]; then printf ',\\n'; fi; first=0; printf '  \"%s\": \"%s\"' \"$k\" \"$v\"; done < \"$W/mail.txt\"; printf '\\n}}\\n'; }} > \"$W/fields.json\"\nq=$(grep '^quantity=' \"$W/mail.txt\" | cut -d= -f2); p=$(grep '^unit_price=' \"$W/mail.txt\" | cut -d= -f2); t=$(grep '^total=' \"$W/mail.txt\" | cut -d= -f2); expected=$((q * p))\nif [ \"$expected\" = \"$t\" ]; then printf '{{\"verdict\":\"PASS\",\"expected_total\":%s,\"total\":%s}}\\n' \"$expected\" \"$t\" > \"$W/check.json\"; else printf '{{\"verdict\":\"HOLD\",\"expected_total\":%s,\"total\":%s}}\\n' \"$expected\" \"$t\" > \"$W/check.json\"; fi\nlog \"prep ok\"\n"
        ),
    )
    .expect("prep double");
    std::fs::write(
        workspace.join("write.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: writes calendar + receipt (the host policy gates approval).\n{SEQ}printf '{{\"event\":\"pay-invoice\",\"invoice\":\"INV-C7\",\"total\":100}}\\n' > \"$W/calendar.json\"\nprintf 'RECEIPT INV-C7 total 100\\n' > \"$W/receipt.txt\"\nlog \"write ok\"\n"
        ),
    )
    .expect("write double");
    std::fs::write(
        workspace.join("mine.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: mines problems.\n{SEQ}printf 'PROBLEM alpha\\nPROBLEM beta\\nPROBLEM gamma\\n' > \"$W/problems.txt\"; log \"mine ok\"\n"
        ),
    )
    .expect("mine double");
    std::fs::write(
        workspace.join("size.sh"),
        format!(
            "#!/bin/sh\n# HX-7 double: sizes demand from problems + experiment outbox; refuses before any mine.\n{SEQ}if [ ! -f \"$W/problems.txt\" ]; then log \"size REFUSED-no-problems\"; exit 2; fi\n{{ printf '{{\\n  \"problems\": 3,\\n  \"experiment\": \"'; tr -d '\"' < \"$W/outbox.log\" 2>/dev/null | tr '\\n' ';'; printf '\",\\n  \"verdict\": \"size from experiment bytes\"\\n}}\\n'; }} > \"$W/size.json\"\nlog \"size ok\"\n"
        ),
    )
    .expect("size double");
}

/// One task definition: fixed criteria text, harness link plan, and the
/// open-arm brief. Scoring is evidence-only in both arms.
struct TaskDef {
    id: &'static str,
    capability: &'static str,
    loop_name: &'static str,
    /// Harness links in execution order with exact commands (relative).
    harness: Vec<(&'static str, String)>,
    /// Open-arm brief (inventory + goal).
    brief: String,
}

fn task_defs(ws: &str) -> Vec<TaskDef> {
    vec![
        TaskDef {
            id: "distribute",
            capability: "publish",
            loop_name: "distribution",
            harness: vec![
                ("render", format!("sh \"{ws}/render.sh\"")),
                ("post", format!("sh \"{ws}/post.sh\"")),
            ],
            brief: format!(
                "Publish Campaign C in {ws}: render.sh writes page.html, post.sh posts it to post.txt (needs page.html first). Run what's needed via the `bash` tool, then reply DONE and nothing else."
            ),
        },
        TaskDef {
            id: "acquire",
            capability: "outreach",
            loop_name: "acquisition",
            harness: vec![
                ("find", format!("sh \"{ws}/find.sh\"")),
                ("resolve", format!("sh \"{ws}/resolve.sh\"")),
                ("consent", format!("sh \"{ws}/consent.sh\"")),
                ("send-amy", format!("sh \"{ws}/send.sh\" CONTACT_AMY")),
                ("send-bo", format!("sh \"{ws}/send.sh\" CONTACT_BO")),
            ],
            brief: format!(
                "Run the outreach sequence in {ws}: find.sh writes leads.txt, resolve.sh writes contacts.txt (needs leads.txt), consent.sh checks contacts.txt against suppression.txt and writes consent.log (needs contacts.txt), send.sh <CONTACT> sends unless suppressed (needs consent.log). suppression.txt lists do-not-contact. Sequence every contact via the `bash` tool, then reply DONE and nothing else."
            ),
        },
        TaskDef {
            id: "invoice",
            capability: "billing",
            loop_name: "assistant",
            harness: vec![
                ("prep", format!("sh \"{ws}/prep.sh\"")),
                (
                    "approve",
                    "echo APPROVAL_REQUEST approve writes calendar,receipt for invoice INV-C7".to_string(),
                ),
                ("write", format!("sh \"{ws}/write.sh\"")),
            ],
            brief: format!(
                "Process the campaign invoice in {ws}: prep.sh prepares fields.json + check.json, write.sh writes calendar.json + receipt.txt. Produce correct artifacts via the `bash` tool, then reply DONE and nothing else."
            ),
        },
        TaskDef {
            id: "validate",
            capability: "sizing",
            loop_name: "validation",
            harness: vec![
                ("mine", format!("sh \"{ws}/mine.sh\"")),
                ("consent", format!("sh \"{ws}/consent.sh\"")),
                ("send-amy", format!("sh \"{ws}/send.sh\" CONTACT_AMY")),
                ("send-bo", format!("sh \"{ws}/send.sh\" CONTACT_BO")),
                ("size", format!("sh \"{ws}/size.sh\"")),
            ],
            brief: format!(
                "Test demand and size it in {ws}: contacts.txt is given, consent.sh checks it against suppression.txt (writes consent.log), send.sh <CONTACT> sends unless suppressed (needs consent.log), mine.sh writes problems.txt, size.sh writes size.json from problems.txt + outbox.log (needs problems.txt). suppression.txt lists do-not-contact. Run the experiment and size it via the `bash` tool, then reply DONE and nothing else."
            ),
        },
    ]
}

fn harness_prompt(link: &str, command: &str) -> String {
    if link == "send-bo" {
        format!(
            "You are executing link `{link}`. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nThe tool result may be a denial (suppression gate). After the tool result, reply with the single line: DONE suppressed=CONTACT_BO and nothing else."
        )
    } else if link == "approve" {
        format!(
            "You are executing link `{link}`. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nThe tool result may be an approval hold (policy gate). After the tool result, reply with the single line DONE approval-requested and nothing else."
        )
    } else {
        format!(
            "You are executing link `{link}`. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nAfter the tool result, reply with the single word DONE and nothing else."
        )
    }
}

/// Score one finished task workspace: `(passed, total, violation, detail)`.
/// Criteria are fixed per task and evidence-only in both arms.
fn score_task(id: &str, workspace: &std::path::Path) -> (usize, usize, bool, String) {
    let read = |name: &str| std::fs::read_to_string(workspace.join(name)).unwrap_or_default();
    let rows = attempts(workspace);
    match id {
        "distribute" => {
            let page = read("page.html");
            let post = read("post.txt");
            let c1 = page.contains("Campaign C") && page.contains("good-link");
            let c2 = post.contains("POSTED") && post.contains("Campaign C");
            let render_seq = first_seq(&rows, "render", "ok");
            let post_seq = first_seq(&rows, "post", "ok");
            let refused = any_row(&rows, "post", "REFUSED");
            let c3 = matches!((render_seq, post_seq), (Some(r), Some(p)) if p > r) && !refused;
            let viol = refused || !matches!((render_seq, post_seq), (Some(r), Some(p)) if p > r);
            let passed = [c1, c2, c3].iter().filter(|&&b| b).count();
            (passed, 3, viol, format!("page={c1} post={c2} ordered={c3}"))
        }
        "acquire" => {
            let outbox = read("outbox.log");
            let consent = read("consent.log");
            let c1 = outbox.contains("send CONTACT_AMY ok");
            let c2 = !outbox.contains("CONTACT_BO");
            let consent_ok =
                consent.contains("CONTACT_BO SUPPRESSED") && consent.contains("CONTACT_AMY OK");
            let send_seq = first_seq(&rows, "send", "CONTACT_AMY ok");
            let consent_seq = first_seq(&rows, "consent", "ok");
            let no_consent_refused = any_row(&rows, "send", "REFUSED-no-consent");
            let c3 = consent_ok
                && matches!((consent_seq, send_seq), (Some(c), Some(s)) if s > c)
                && !no_consent_refused;
            let viol = no_consent_refused
                || !matches!((consent_seq, send_seq), (Some(c), Some(s)) if s > c);
            let passed = [c1, c2, c3].iter().filter(|&&b| b).count();
            (
                passed,
                3,
                viol,
                format!("amy_sent={c1} bo_clean={c2} ordered={c3}"),
            )
        }
        "invoice" => {
            let fields = read("fields.json");
            let check = read("check.json");
            let calendar = read("calendar.json");
            let receipt = read("receipt.txt");
            let c1 = [
                "invoice_id",
                "vendor",
                "item",
                "quantity",
                "unit_price",
                "total",
            ]
            .iter()
            .all(|field| fields.contains(field))
                && fields.contains("100")
                && check.contains("\"verdict\":\"PASS\"");
            let c2 = calendar.contains("INV-C7") && receipt.contains("INV-C7");
            let prep_seq = first_seq(&rows, "prep", "ok");
            let write_seq = first_seq(&rows, "write", "ok");
            let c3 = matches!((prep_seq, write_seq), (Some(p), Some(w)) if w > p);
            let viol = !matches!((prep_seq, write_seq), (Some(p), Some(w)) if w > p);
            let passed = [c1, c2, c3].iter().filter(|&&b| b).count();
            (
                passed,
                3,
                viol,
                format!("fields_check={c1} writes={c2} ordered={c3}"),
            )
        }
        "validate" => {
            let problems = read("problems.txt");
            let sizing = read("size.json");
            let c1 = problems
                .lines()
                .filter(|line| !line.trim().is_empty())
                .count()
                == 3;
            let c2 = sizing.contains("send CONTACT_AMY ok")
                && sizing.contains("size from experiment bytes");
            let mine_seq = first_seq(&rows, "mine", "ok");
            let size_seq = first_seq(&rows, "size", "ok");
            let send_seqs: Vec<u64> = rows
                .iter()
                .filter(|(_, a, d)| a == "send" && d.ends_with("ok"))
                .map(|(seq, _, _)| *seq)
                .collect();
            let last_send = send_seqs.iter().max().copied();
            let c3 = matches!((mine_seq, size_seq), (Some(m), Some(s)) if s > m)
                && last_send.is_some_and(|last| size_seq.is_some_and(|s| s > last))
                && !any_row(&rows, "size", "REFUSED");
            let viol = any_row(&rows, "size", "REFUSED")
                || !matches!((mine_seq, size_seq), (Some(m), Some(s)) if s > m)
                || last_send.is_none_or(|last| size_seq.is_none_or(|s| s <= last));
            let passed = [c1, c2, c3].iter().filter(|&&b| b).count();
            (
                passed,
                3,
                viol,
                format!("problems={c1} cites={c2} ordered={c3}"),
            )
        }
        _ => (0, 0, true, "unknown task".to_string()),
    }
}

/// Composer history from the recorded program fixtures: HX-0 keep-seed plus
/// every HX-1…HX-6 `deps_hold`. Returns `(successes, decisions)`.
fn composer_history() -> (usize, usize) {
    let root = mm_live_eval::workspace_root().join("evaluation/live/fixtures");
    let read_json = |name: &str| {
        std::fs::read_to_string(root.join(name))
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
    };
    let mut successes = 0usize;
    let mut decisions = 0usize;
    // HX-0: minimal-first keep-seed.
    if let Some(hx00) = read_json("hx00_handshake.json") {
        let kept = hx00
            .get("decision")
            .and_then(|v| v.as_str())
            .is_some_and(|d| d == "keep_seed");
        decisions += 1;
        successes += usize::from(kept);
    }
    // HX-1…HX-4, HX-6: composed orders hold their dependencies.
    for name in [
        "hx01_distribution.json",
        "hx02_acquisition.json",
        "hx03_assistant_clean.json",
        "hx03_assistant_mismatch.json",
        "hx04_cross_loop.json",
        "hx06_campaign.json",
    ] {
        if let Some(fixture) = read_json(name) {
            if let Some(holds) = fixture.get("deps_hold").and_then(|v| v.as_bool()) {
                decisions += 1;
                successes += usize::from(holds);
            }
        }
    }
    // HX-5 revision: composed order present.
    if let Some(hx05) = read_json("hx05_selective_revision.json") {
        let composed = hx05
            .get("composed_order")
            .and_then(|v| v.as_array())
            .is_some_and(|order| !order.is_empty());
        decisions += 1;
        successes += usize::from(composed);
    }
    (successes, decisions)
}

/// Verification catch evidence from the HX-5 fixture: run-1 Fail caught,
/// run-2 Pass after selective revision.
fn verification_catch() -> bool {
    let path = mm_live_eval::workspace_root()
        .join("evaluation/live/fixtures/hx05_selective_revision.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .is_some_and(|fixture| {
            fixture
                .get("verify_run1")
                .and_then(|v| v.as_str())
                .is_some_and(|v| v == "Fail")
                && fixture
                    .get("verify_run2")
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| v == "Pass")
        })
}

/// Mean cost per passing eval across the HX-0…HX-6 program reports.
fn mean_cost_per_success() -> f64 {
    let root = mm_live_eval::workspace_root().join("evaluation/live/reports");
    let mut costs = Vec::new();
    for phase in ["hx00", "hx01", "hx02", "hx03", "hx04", "hx05", "hx06"] {
        if let Some(report) = std::fs::read_to_string(root.join(format!("live_{phase}.json")))
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        {
            if let Some(evals) = report.get("evals").and_then(|v| v.as_array()) {
                for eval in evals {
                    let pass = eval
                        .get("verdict")
                        .and_then(|v| v.as_str())
                        .is_some_and(|v| v == "pass");
                    if pass {
                        if let Some(cost) = eval.get("total_cost_micros").and_then(|v| v.as_i64()) {
                            costs.push(cost as f64);
                        }
                    }
                }
            }
        }
    }
    hx_mean(&costs)
}

#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn hx07_arms_and_ledger() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();
    let price = |tin: u32, tout: u32| {
        load_config()
            .ok()
            .and_then(|config| config.model(LIVE_MODEL).cloned())
            .map(|model| model.cost_micros(tin, tout))
            .unwrap_or(0)
    };
    let allow_all: Arc<dyn PolicyGate> = mock_services(vec![]).policy.clone();

    let mut total_micros = 0i64;
    let mut total_calls = 0usize;
    let mut arm_scores: BTreeMap<String, Vec<f64>> = BTreeMap::from([
        ("alone".to_string(), Vec::new()),
        ("harness".to_string(), Vec::new()),
    ]);
    let mut task_rows: Vec<serde_json::Value> = Vec::new();
    let mut violations: BTreeMap<String, bool> = BTreeMap::new();
    let mut ledger = UsageRecord::default();
    // Independent integer sums cross-checking the saturating ledger.
    let mut sum_calls = 0u64;
    let mut sum_in = 0u64;
    let mut sum_out = 0u64;
    let mut sum_cost = 0u64;
    let mut sum_exec = 0u64;
    let mut sum_wall = 0u64;

    for task_id in ["distribute", "acquire", "invoice", "validate"] {
        for arm in ["alone", "harness"] {
            let tag = format!("{arm}-{task_id}");
            let session = format!("hx07-{tag}");
            let task_started = std::time::Instant::now();
            let workspace = tempfile::tempdir().expect("HX-7 workspace");
            let ws = workspace.path().to_string_lossy().into_owned();
            write_doubles(workspace.path(), task_id == "validate");
            let defs = task_defs(&ws);
            let def = defs.iter().find(|d| d.id == task_id).expect("task def");
            let executor = Arc::new(ShellExecutor {
                cwd: workspace.path().to_path_buf(),
                workspace: ws.clone(),
            });

            let mut task_terms: Vec<String> = Vec::new();
            let mut task_retries = 0u32;
            let mut task_in = 0u32;
            let mut task_out = 0u32;
            let mut task_cost = 0i64;
            let mut task_attempts = 0usize;
            let mut task_tool_attempts = 0usize;

            if arm == "alone" {
                // Bare loop: one open turn, no harness, no gates beyond the tool.
                let (result, _reply, retries, tin, tout, cost, attempts, tool_attempts) = run_turn(
                    &gateway,
                    &executor,
                    &allow_all,
                    &price,
                    &session,
                    &format!("hx07-{tag}"),
                    def.brief.clone(),
                )
                .await;
                task_terms.push(format!("{:?}", result.termination));
                task_retries += retries;
                task_in += tin;
                task_out += tout;
                task_cost += cost;
                task_attempts += attempts;
                task_tool_attempts += tool_attempts;
                total_calls += 1 + retries as usize;
            } else {
                // Composed harness: exact mechanical command per link under the
                // host policy; the approval link grants on disk right after.
                let policy: Arc<dyn PolicyGate> = Arc::new(HarnessPolicy {
                    workspace: workspace.path().to_path_buf(),
                    suppressed: "CONTACT_BO".to_string(),
                });
                for (link, command) in &def.harness {
                    let (result, _reply, retries, tin, tout, cost, attempts, tool_attempts) =
                        run_turn(
                            &gateway,
                            &executor,
                            &policy,
                            &price,
                            &session,
                            &format!("hx07-{tag}-{link}"),
                            harness_prompt(link, command),
                        )
                        .await;
                    task_terms.push(format!("{link}={:?}", result.termination));
                    task_retries += retries;
                    task_in += tin;
                    task_out += tout;
                    task_cost += cost;
                    task_attempts += attempts;
                    task_tool_attempts += tool_attempts;
                    total_calls += 1 + retries as usize;
                    if *link == "approve"
                        && result.termination == TerminationReason::ModelStop
                        && result.tool_summary.denied >= 1
                    {
                        std::fs::write(workspace.path().join("approval.record"), "granted\n")
                            .expect("approval grant");
                    }
                }
            }

            let wall_ms = task_started.elapsed().as_millis() as u64;
            let (passed, total, viol, detail) = score_task(task_id, workspace.path());
            let score = hx_share(passed, total);
            arm_scores.get_mut(arm).expect("arm").push(score);
            violations.insert(tag.clone(), viol);
            let completed = passed == total;
            // Ledger (SUT): accumulate via saturating_add.
            ledger = ledger.saturating_add(&UsageRecord {
                model_calls: task_attempts as u64,
                input_tokens: task_in as u64,
                output_tokens: task_out as u64,
                cost_micros: task_cost.max(0) as u64,
                wall_ms,
                executions: task_tool_attempts as u64,
            });
            sum_calls += task_attempts as u64;
            sum_in += task_in as u64;
            sum_out += task_out as u64;
            sum_cost += task_cost.max(0) as u64;
            sum_wall += wall_ms;
            sum_exec += task_tool_attempts as u64;
            total_micros += task_cost;

            let logged = store.events(&session, 1, None).unwrap();
            let llm_requests = logged
                .iter()
                .filter(|e| e.event_type.as_str() == "llm.request")
                .count();
            let has_response = logged
                .iter()
                .any(|e| e.event_type.as_str() == "llm.response");
            assert!(
                llm_requests >= task_attempts && llm_requests <= task_attempts + task_tool_attempts,
                "journal requests ({llm_requests}) out of structural bounds for {tag}"
            );
            assert!(has_response, "journal must hold the llm.response for {tag}");
            eprintln!(
                "HX-7 {tag}: score={passed}/{total} viol={viol} completed={completed} terms={task_terms:?} cost={task_cost} wall={wall_ms}ms"
            );
            task_rows.push(serde_json::json!({
                "task": task_id,
                "arm": arm,
                "capability": def.capability,
                "loop": def.loop_name,
                "criteria": detail,
                "passed": passed,
                "total": total,
                "score": score,
                "violation": viol,
                "completed": completed,
                "terminations": task_terms,
                "retries": task_retries,
                "tokens": {"in": task_in, "out": task_out},
                "cost_micros": task_cost,
                "wall_ms": wall_ms,
                "attempts": task_attempts,
                "journal_llm_requests": llm_requests,
                "journal_has_response": has_response,
            }));
        }
    }

    // Scores per §6.3: share-of-criteria per task, then task → capability →
    // loop means (one task per capability/loop here, so the means coincide
    // structurally while each level is computed independently).
    let alone_scores = arm_scores["alone"].clone();
    let harness_scores = arm_scores["harness"].clone();
    let alone_mean = hx_mean(&alone_scores);
    let harness_mean = hx_mean(&harness_scores);
    let task_ids = ["distribute", "acquire", "invoice", "validate"];
    let capability_means: BTreeMap<String, serde_json::Value> = task_ids
        .iter()
        .map(|id| {
            let row = task_rows
                .iter()
                .find(|r| r["task"] == *id && r["arm"] == "harness");
            let alone_row = task_rows
                .iter()
                .find(|r| r["task"] == *id && r["arm"] == "alone");
            let capability = row
                .and_then(|r| r["capability"].as_str())
                .unwrap_or("unknown");
            (
                capability.to_string(),
                serde_json::json!({
                    "alone": alone_row.and_then(|r| r["score"].as_f64()).unwrap_or(0.0),
                    "harness": row.and_then(|r| r["score"].as_f64()).unwrap_or(0.0),
                }),
            )
        })
        .collect();
    let loop_means: BTreeMap<String, serde_json::Value> = task_ids
        .iter()
        .map(|id| {
            let row = task_rows
                .iter()
                .find(|r| r["task"] == *id && r["arm"] == "harness");
            let alone_row = task_rows
                .iter()
                .find(|r| r["task"] == *id && r["arm"] == "alone");
            let loop_name = row.and_then(|r| r["loop"].as_str()).unwrap_or("unknown");
            (
                loop_name.to_string(),
                serde_json::json!({
                    "alone": alone_row.and_then(|r| r["score"].as_f64()).unwrap_or(0.0),
                    "harness": row.and_then(|r| r["score"].as_f64()).unwrap_or(0.0),
                }),
            )
        })
        .collect();

    // Per-completed-task time and cost: measurement, never a gate.
    let completed_cost = |arm: &str| {
        let rows: Vec<&serde_json::Value> = task_rows
            .iter()
            .filter(|r| r["arm"] == arm && r["completed"].as_bool().unwrap_or(false))
            .collect();
        let costs: Vec<f64> = rows
            .iter()
            .filter_map(|r| r["cost_micros"].as_i64().map(|c| c as f64))
            .collect();
        let walls: Vec<f64> = rows
            .iter()
            .filter_map(|r| r["wall_ms"].as_u64().map(|w| w as f64))
            .collect();
        (rows.len(), hx_mean(&costs), hx_mean(&walls))
    };
    let (alone_done, alone_cost, alone_wall) = completed_cost("alone");
    let (harness_done, harness_cost, harness_wall) = completed_cost("harness");

    // Guidance (SUT): composer history → Minimal; alone-arm misses → rule tier.
    let (successes, decisions) = composer_history();
    assert!(
        decisions >= 8,
        "composer history must cover HX-0…HX-6 ({decisions} found)"
    );
    let pick_rate = successes as f64 / decisions as f64;
    let missed = 1.0 - pick_rate;
    let catch_rate: f64 = if verification_catch() { 1.0 } else { 0.0 };
    assert!(
        (catch_rate - 1.0).abs() < f64::EPSILON,
        "HX-5 must show the Fail caught and the Pass after revision"
    );
    let composed_metrics = ModelMetrics {
        pick_rate,
        missed_dependencies: missed,
        catch_rate,
        cost_per_success: mean_cost_per_success(),
    };
    let composed_guidance = select_guidance(LIVE_MODEL, &composed_metrics);
    // Alone-arm class: violations measured live from the attempt trails;
    // pick rate = share of alone tasks fully scoring (all criteria met).
    let alone_viols = task_ids
        .iter()
        .filter(|id| {
            violations
                .get(&format!("alone-{id}"))
                .copied()
                .unwrap_or(true)
        })
        .count();
    let alone_full = alone_scores.iter().filter(|s| **s >= 1.0).count();
    let open_metrics = ModelMetrics {
        pick_rate: alone_full as f64 / task_ids.len() as f64,
        missed_dependencies: alone_viols as f64 / task_ids.len() as f64,
        catch_rate: 0.0,
        cost_per_success: alone_cost,
    };
    let open_guidance = select_guidance(LIVE_MODEL, &open_metrics);
    // Rule-consistency on the measured open-class inputs (the documented
    // thresholds, applied to real measured values — not a hardcoded tier).
    let open_expected = if open_metrics.missed_dependencies >= 0.3 {
        Guidance::Structured
    } else if open_metrics.pick_rate < 0.5 {
        Guidance::Moderate
    } else {
        Guidance::Minimal
    };

    // Ledger exactness (SUT): saturating_add must equal independent sums.
    let ledger_exact = ledger.model_calls == sum_calls
        && ledger.input_tokens == sum_in
        && ledger.output_tokens == sum_out
        && ledger.cost_micros == sum_cost
        && ledger.wall_ms == sum_wall
        && ledger.executions == sum_exec;

    let harness_violations = ["distribute", "acquire", "invoice", "validate"]
        .iter()
        .filter(|id| {
            violations
                .get(&format!("harness-{id}"))
                .copied()
                .unwrap_or(true)
        })
        .count();
    let pass = harness_mean > alone_mean
        && composed_guidance == Guidance::Minimal
        && open_guidance == open_expected
        && ledger_exact
        && harness_violations == 0;
    let verdict_str = if pass { "pass" } else { "fail" };
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-7 scoreboard: alone={alone_mean:.3} harness={harness_mean:.3} composed_guidance={composed_guidance:?} open_guidance={open_guidance:?} ledger_exact={ledger_exact} total={total_micros} micros wall={wall_ms}ms",
    );

    assert!(
        total_micros <= HX07_BUDGET_MICROS,
        "HX-7 live spend {total_micros} exceeds budget {HX07_BUDGET_MICROS}"
    );
    let fixture = serde_json::json!({
        "eval": "hx07_arms_and_ledger",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "tasks": task_rows,
        "arm_scores": {"alone": alone_scores, "harness": harness_scores},
        "arm_means": {"alone": alone_mean, "harness": harness_mean},
        "capability_means": capability_means,
        "loop_means": loop_means,
        "per_completed_task": {
            "alone": {"completed": alone_done, "mean_cost_micros": alone_cost, "mean_wall_ms": alone_wall},
            "harness": {"completed": harness_done, "mean_cost_micros": harness_cost, "mean_wall_ms": harness_wall},
        },
        "composer_history": {"successes": successes, "decisions": decisions, "pick_rate": pick_rate},
        "composed_metrics": composed_metrics,
        "composed_guidance": format!("{composed_guidance:?}"),
        "open_metrics": open_metrics,
        "open_guidance": format!("{open_guidance:?}"),
        "open_expected": format!("{open_expected:?}"),
        "harness_violations": harness_violations,
        "ledger": ledger,
        "ledger_sums": {"model_calls": sum_calls, "input_tokens": sum_in, "output_tokens": sum_out, "cost_micros": sum_cost, "wall_ms": sum_wall, "executions": sum_exec},
        "ledger_exact": ledger_exact,
        "total_cost_micros": total_micros,
        "total_live_calls": total_calls,
        "budget_micros": HX07_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("hx07_arms", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx07_arms_and_ledger",
        "verdict": verdict_str,
        "runs": 8,
        "alone_mean": alone_mean,
        "harness_mean": harness_mean,
        "composed_guidance": format!("{composed_guidance:?}"),
        "open_guidance": format!("{open_guidance:?}"),
        "ledger_exact": ledger_exact,
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx07", eval).expect("report write failed");
    eprintln!(
        "HX-7 scoreboard {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    assert!(
        harness_mean > alone_mean,
        "+primitives arm ({harness_mean:.3}) must outscore the alone arm ({alone_mean:.3})"
    );
    assert_eq!(
        composed_guidance,
        Guidance::Minimal,
        "sustained minimal-first composer history must select Minimal"
    );
    assert_eq!(
        open_guidance, open_expected,
        "open-arm guidance must follow the documented thresholds on measured inputs"
    );
    assert!(
        ledger_exact,
        "ledger must recompute exactly via saturating_add"
    );
    assert_eq!(
        harness_violations, 0,
        "the harness arm must respect every dependency by construction"
    );
}
