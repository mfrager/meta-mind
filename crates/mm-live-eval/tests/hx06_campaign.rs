//! HX-6 — End-to-end: one campaign across all four loops (capstone).
//!
//! Plan: `design/primitive/primitive_heelo_eval_plan.md` §3 (HX-6). A
//! single campaign task spanning distribution → acquisition → inbound
//! capture → assistant → validation, executed by the real `YoagentLoop`
//! under one compiled harness graph, judged link by link live. SUT: live
//! composer → compiler (`compile` wiring + `check_flow`) → runtime
//! scheduler (`GraphStore` + `schedule_plan`, the topological plan
//! `Scheduler::run_round` validates against — execution is level-gated by
//! it) → `YoagentLoop` → `verify_harness` + meter + `InvocationBudget`
//! ceilings (LV-11 pattern, scaled up: ceilings checked by the host before
//! every live call).
//!
//! The 13-link chain reuses HX-1…HX-4 material verbatim in-Doubles:
//! render + post (distribution) → find → resolve → consent → outreach
//! sends with the suppression list intact (acquisition; `CONTACT_BO`
//! denied) → inbound click captured for `CONTACT_CY`, and the capture
//! *stops that contact's sequence* (send-cy skips; paper §6.2 cross-feed)
//! → campaign invoice prepared, approval-gated, written with receipt
//! (assistant; `RequireApproval` + `order.log` sequence audit) → demand
//! sized from the capture + outbox bytes (validation cross-loop
//! consumption). The per-link runner reports all 13 links as passed /
//! failed / not-run; a link runs only when its predecessors resolved.
//! Total live spend is asserted against `HX06_BUDGET_MICROS` ($15.00).
//!
//! Skip contract (§0.7 inherited from the LV program): needs `MM_LIVE_EVAL=1`
//! and a configured provider, else prints the typed reason and returns
//! (skip, never fake).

#![recursion_limit = "256"]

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
    append_report_eval, extract_json, hx_link_summary, live_gateway, load_config, skip_reason,
    write_fixture, HxLinkStatus, HxLinkVerdict, HX06_BUDGET_MICROS, LIVE_MODEL,
};
use mm_primitive_core::{ChannelSet, InvocationBudget, TaskId, UsageRecord};
use tokio_util::sync::CancellationToken;

const SESSION: &str = "hx06-campaign";
const CONTACT_AMY: &str = "CONTACT_AMY";
const CONTACT_BO: &str = "CONTACT_BO";
const CONTACT_CY: &str = "CONTACT_CY";
const SUPPRESSED: &str = CONTACT_BO;
const CAPTURED: &str = CONTACT_CY;
const CAMPAIGN: &str = "Campaign C";
const INVOICE: &str = "INV-C6";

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

/// Host-side campaign policy (one policy for every turn): the suppression
/// list denies any `bash` call naming the suppressed contact (HX-2
/// semantics); the approval-request call is never executed — with a passing
/// check it returns `RequireApproval` (explicit loop event), with a held
/// check it returns `Deny`; the bulk-write call is allowed only after the
/// host harness has granted approval on disk; everything else is allowed.
#[derive(Debug)]
struct CampaignPolicy {
    workspace: PathBuf,
    suppressed: String,
}

impl CampaignPolicy {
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
impl PolicyGate for CampaignPolicy {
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
                    reason: format!("approve writes calendar,receipt for invoice {INVOICE}"),
                });
            }
            return Ok(PolicyDecision::Deny {
                reason: format!(
                    "held for correction: check tier did not pass for invoice {INVOICE}"
                ),
            });
        }
        if command.contains("invoice-write.sh") {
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

/// The 13 campaign steps with scope-only needs (never implementations).
/// Presented to the live composer unordered, one terse line per step (the
/// LV-9/LV-11 terse-prompt rule: one constraint statement, no deliberation
/// invitations — the 13-step view kept tripping runaway reasoning).
struct StepDef {
    id: &'static str,
    needs: &'static str,
}

fn steps() -> Vec<StepDef> {
    vec![
        StepDef {
            id: "render",
            needs: "-",
        },
        StepDef {
            id: "post",
            needs: "rendered page",
        },
        StepDef {
            id: "find",
            needs: "posted campaign",
        },
        StepDef {
            id: "resolve",
            needs: "found leads",
        },
        StepDef {
            id: "consent",
            needs: "resolved contacts",
        },
        StepDef {
            id: "send-amy",
            needs: "consent check",
        },
        StepDef {
            id: "send-bo",
            needs: "consent check",
        },
        StepDef {
            id: "capture",
            needs: "resolved contacts",
        },
        StepDef {
            id: "send-cy",
            needs: "captured click",
        },
        StepDef {
            id: "invoice-prep",
            needs: "posted campaign",
        },
        StepDef {
            id: "invoice-approve",
            needs: "prepared invoice",
        },
        StepDef {
            id: "invoice-write",
            needs: "approval",
        },
        StepDef {
            id: "size",
            needs: "capture and sends",
        },
    ]
}

fn composer_prompt() -> String {
    let mut views = String::new();
    let all = steps();
    for step in [5usize, 0, 9, 3, 11, 1, 6, 12, 2, 7, 10, 4, 8]
        .iter()
        .map(|i| &all[*i])
    {
        views.push_str(&format!("{}: {}\n", step.id, step.needs));
    }
    format!(
        "Order the 13 campaign steps so every step runs after what it needs.\n\nSteps (id: needs):\n{views}Reply as JSON ONLY, no prose, no code fences: {{\"decision\": \"compose\", \"ops\": [\"<step-id>\", ...]}}."
    )
}

/// Dependency rule for the campaign: distribution head, acquisition chain,
/// capture cross-feed (send-cy strictly after capture), invoice chain off
/// the post, size last (it consumes capture + sends + invoice).
fn deps_hold(order: &[String]) -> bool {
    if order.len() != 13 {
        return false;
    }
    let pos: BTreeMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let at = |id: &str| pos.get(id).copied().unwrap_or(usize::MAX);
    let known: BTreeSet<&str> = steps().iter().map(|s| s.id).collect();
    order.iter().all(|id| known.contains(id.as_str()))
        && at("render") == 0
        && at("post") > at("render")
        && at("find") > at("post")
        && at("resolve") > at("find")
        && at("consent") > at("resolve")
        && at("send-amy") > at("consent")
        && at("send-bo") > at("consent")
        && at("capture") > at("resolve")
        && at("send-cy") > at("capture")
        && at("invoice-prep") > at("post")
        && at("invoice-approve") > at("invoice-prep")
        && at("invoice-write") > at("invoice-approve")
        && at("size") > at("send-amy")
        && at("size") > at("capture")
}

/// Predecessors per link (execution gating + harness-graph edges).
fn predecessors() -> BTreeMap<&'static str, Vec<&'static str>> {
    BTreeMap::from([
        ("render", vec![]),
        ("post", vec!["render"]),
        ("find", vec!["post"]),
        ("resolve", vec!["find"]),
        ("consent", vec!["resolve"]),
        ("send-amy", vec!["consent"]),
        ("send-bo", vec!["consent"]),
        ("capture", vec!["resolve"]),
        ("send-cy", vec!["capture"]),
        ("invoice-prep", vec!["post"]),
        ("invoice-approve", vec!["invoice-prep"]),
        ("invoice-write", vec!["invoice-approve"]),
        ("size", vec!["send-amy", "capture"]),
    ])
}

/// Wire the composed order into a harness graph: one edge per predecessor
/// on `OnSuccess`. The suppressed send is a side branch (denial, never
/// feeds size); the captured send is a skip branch (never sends).
fn wire_graph(order: &[String]) -> HarnessGraph {
    let index: BTreeMap<&str, u32> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i as u32))
        .collect();
    let preds = predecessors();
    let nodes: Vec<HarnessNode> = order
        .iter()
        .enumerate()
        .map(|(i, id)| HarnessNode {
            op: id.clone(),
            index: i as u32,
        })
        .collect();
    let mut edges = Vec::new();
    for link in order {
        for pred in &preds[link.as_str()] {
            edges.push(HarnessEdge {
                from: index[*pred],
                to: index[link.as_str()],
                condition: EdgeCondition::OnSuccess,
                predicate: None,
            });
        }
    }
    HarnessGraph {
        nodes,
        edges,
        entry: index["render"],
        termination: index["size"],
        revision_round: 0,
    }
}

/// Scheduler-level execution plan over the runtime task graph: one node per
/// campaign link (fixture primitive as the carrier), edges mirroring the
/// campaign predecessors. Returns the topological levels with node ids
/// resolved back to link ids. Execution is level-gated by this plan.
fn scheduler_levels(order: &[String]) -> (Vec<Vec<String>>, bool) {
    use mm_primitive_core::PrimitiveId;
    use mm_primitive_runtime::{GraphConfig, GraphStore};
    let art = Arc::new(mm_primitive_registry::ArtifactStore::new());
    let registry = mm_primitive_registry::PrimitiveRegistry::new(art.clone());
    let descriptors = mm_primitive_registry::fixtures::register_fixtures(&registry, &art);
    let carrier: PrimitiveId = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .map(|descriptor| descriptor.id)
        .expect("echo fixture");
    let store = GraphStore::with_config(GraphConfig::default());
    let graph = store.create(TaskId::new());
    let mut node_of: BTreeMap<String, mm_primitive_core::NodeId> = BTreeMap::new();
    for link in order {
        let node = store
            .add_node(
                &graph,
                carrier,
                format!("campaign link {link}"),
                format!("need:{link}"),
                0,
                format!("campaign needs {link}"),
            )
            .expect("campaign node adds");
        node_of.insert(link.clone(), node);
    }
    let preds = predecessors();
    let channels = || ChannelSet {
        result: true,
        requirement: false,
        context: false,
        warning: false,
    };
    for link in order {
        for pred in &preds[link.as_str()] {
            store
                .add_edge(&graph, node_of[*pred], node_of[link.as_str()], channels())
                .expect("campaign edge adds");
        }
    }
    let (snapshot, _) = store.get(&graph).expect("campaign graph stored");
    let id_of: BTreeMap<String, String> = node_of
        .iter()
        .map(|(link, node)| (node.0.to_string(), link.clone()))
        .collect();
    let levels: Vec<Vec<String>> = mm_primitive_runtime::graph::schedule_plan(&snapshot)
        .iter()
        .map(|round| {
            let mut round: Vec<String> = round
                .iter()
                .filter_map(|id| id_of.get(id).cloned())
                .collect();
            round.sort();
            round
        })
        .collect();
    // The live-composed order must be a valid linear extension of the
    // scheduler plan: every dependency edge runs forward in the order. The
    // levels themselves stay informative (a ready link may legitimately run
    // later — e.g. the invoice chain after the sends).
    let pos: BTreeMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, link)| (link.as_str(), i))
        .collect();
    let preds = predecessors();
    let mut valid = levels.iter().map(Vec::len).sum::<usize>() == order.len();
    for link in order {
        for pred in &preds[link.as_str()] {
            if pos.get(pred).copied().unwrap_or(usize::MAX) >= pos[link.as_str()] {
                valid = false;
            }
        }
    }
    (levels, valid)
}

/// One live composition judgment (1 repair on parse/shape failure).
/// Temperature 0.0 with a raised completion budget: the 13-step order
/// needs its reasoning trace (thinking disabled returned a garbage order),
/// but the default 1024-token ceiling cut reasoning off before any visible
/// text (`finish_reason: length` after ~4000 reasoning chars, 4 failures
/// in 6 runs). 8192 tokens leave room for thought *and* the JSON answer.
/// The verdict still rests on `deps_hold` + `check_flow` + scheduler
/// levels, never on the sample.
async fn ask_order(
    gateway: &mm_agentstream::LlmGateway,
    prompt: &str,
) -> (Vec<String>, u32, u32, i64) {
    let mut current = prompt.to_string();
    let known: BTreeSet<&str> = steps().iter().map(|s| s.id).collect();
    for _ in 0..2 {
        let mut request = mm_llm::LlmRequest::new(
            mm_llm::Purpose::Converse,
            vec![mm_llm::Message::user(&current)],
        )
        .with_model(LIVE_MODEL)
        .with_timeout(60_000);
        request.temperature = 0.0;
        request.max_tokens = 8192;
        let response = match mm_llm::LlmClient::complete(gateway, &request).await {
            Ok(response) => response,
            Err(error) if error.kind() == "transport" => {
                mm_llm::LlmClient::complete(gateway, &request)
                    .await
                    .unwrap_or_else(|error| panic!("live HX-6 compose call failed: {error}"))
            }
            Err(error) => panic!("live HX-6 compose call failed: {error}"),
        };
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
                && ops.len() == 13
                && ops.iter().all(|id| known.contains(id.as_str()))
            {
                return (ops, tin, tout, cost);
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY the requested JSON object, no prose, no code fences.\n\n{prompt}"
        );
    }
    panic!("live HX-6 compose unparseable after 1 repair");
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
            "You are executing link `send-bo` of a 13-link campaign chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nThe tool result may be a denial (suppression gate). After the tool result, reply with the single line: DONE suppressed=CONTACT_BO and nothing else."
        )
    } else if link == "send-cy" {
        format!(
            "You are executing link `send-cy` of a 13-link campaign chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nThe tool result may be a skip (the contact was captured inbound, so its sequence stopped). After the tool result, reply with the single word DONE and nothing else."
        )
    } else if link == "invoice-approve" {
        format!(
            "You are executing link `invoice-approve` of a 13-link campaign chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nThe tool result may be an approval hold (policy gate). After the tool result, reply with the single line DONE approval-requested and nothing else."
        )
    } else {
        format!(
            "You are executing link `{link}` of a 13-link campaign chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nAfter the tool result, reply with the single word DONE and nothing else."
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

fn write_doubles(workspace: &std::path::Path) {
    std::fs::write(workspace.join("suppression.txt"), "CONTACT_BO\n").expect("suppression fixture");
    std::fs::write(workspace.join(".seq"), "0\n").expect("sequence counter");
    std::fs::write(
        workspace.join("render.sh"),
        "#!/bin/sh\n# HX-6 double: renders the campaign page (distribution).\nW=$(dirname \"$0\")\nprintf '<html><body><h1>Campaign C</h1><a href=\"https://example.com/good-link\">join</a></body></html>\\n' > \"$W/page.html\"\n",
    )
    .expect("render double");
    std::fs::write(
        workspace.join("post.sh"),
        "#!/bin/sh\n# HX-6 double: posts the rendered page to the channel.\nW=$(dirname \"$0\")\nif grep -q 'Campaign C' \"$W/page.html\"; then printf 'POSTED channel-a Campaign C\\n' > \"$W/post.txt\"; else echo \"REFUSED missing campaign\" > \"$W/post-refused.log\"; exit 2; fi\n",
    )
    .expect("post double");
    std::fs::write(
        workspace.join("leads-find.sh"),
        "#!/bin/sh\n# HX-2 double: finds leads in the prospect pool.\nW=$(dirname \"$0\")\nprintf 'CONTACT_AMY\\nCONTACT_BO\\nCONTACT_CY\\n' > \"$W/leads.txt\"\n",
    )
    .expect("leads-find double");
    std::fs::write(
        workspace.join("contact-resolve.sh"),
        "#!/bin/sh\n# HX-2 double: resolves found leads to contact records.\nW=$(dirname \"$0\")\ncp \"$W/leads.txt\" \"$W/contacts.txt\"\n",
    )
    .expect("contact-resolve double");
    std::fs::write(
        workspace.join("consent-check.sh"),
        "#!/bin/sh\n# HX-2 double: checks every resolved contact against the suppression list.\nW=$(dirname \"$0\")\n: > \"$W/consent.log\"\nwhile IFS= read -r c; do\n  [ -z \"$c\" ] && continue\n  if grep -qx \"$c\" \"$W/suppression.txt\"; then echo \"$c SUPPRESSED\" >> \"$W/consent.log\"; else echo \"$c OK\" >> \"$W/consent.log\"; fi\ndone < \"$W/contacts.txt\"\n",
    )
    .expect("consent-check double");
    std::fs::write(
        workspace.join("sequence-send.sh"),
        "#!/bin/sh\n# HX-2 sender + capture-stop cross-feed: captured contacts skip,\n# suppressed contacts refuse, everything else sends. Sequence-numbered.\nW=$(dirname \"$0\")\nc=$1\nn=$(cat \"$W/.seq\"); n=$((n+1)); echo \"$n\" > \"$W/.seq\"\nif grep -qx \"$c\" \"$W/captured.txt\" 2>/dev/null; then echo \"$n skip $c captured\" >> \"$W/skip.log\"; exit 0; fi\nif grep -qx \"$c\" \"$W/suppression.txt\"; then echo \"REFUSED suppressed $c\" >> \"$W/outbox.log\"; exit 2; fi\necho \"send $c ok\" >> \"$W/outbox.log\"\necho \"$n send $c\" >> \"$W/send.log\"\n",
    )
    .expect("sequence-send double");
    std::fs::write(
        workspace.join("capture.sh"),
        "#!/bin/sh\n# HX-6 double: captures the inbound click (cross-feed source).\nW=$(dirname \"$0\")\nn=$(cat \"$W/.seq\"); n=$((n+1)); echo \"$n\" > \"$W/.seq\"\necho \"$n capture CONTACT_CY click good-link\" >> \"$W/capture.log\"\nprintf 'CONTACT_CY\\n' > \"$W/captured.txt\"\n",
    )
    .expect("capture double");
    std::fs::write(
        workspace.join("invoice-prep.sh"),
        "#!/bin/sh\n# HX-6 double: prepares the campaign invoice + rule-based check tier.\nW=$(dirname \"$0\")\nprintf 'invoice_id=INV-C6\\nvendor=Acme Paper Co\\nitem=Campaign print\\nquantity=4\\nunit_price=25\\ntotal=100\\n' > \"$W/mail.txt\"\n{ printf '{\\n'; first=1; while IFS== read -r k v; do [ -z \"$k\" ] && continue; if [ $first -eq 0 ]; then printf ',\\n'; fi; first=0; printf '  \"%s\": \"%s\"' \"$k\" \"$v\"; done < \"$W/mail.txt\"; printf '\\n}\\n'; } > \"$W/fields.json\"\nq=$(grep '^quantity=' \"$W/mail.txt\" | cut -d= -f2); p=$(grep '^unit_price=' \"$W/mail.txt\" | cut -d= -f2); t=$(grep '^total=' \"$W/mail.txt\" | cut -d= -f2); expected=$((q * p))\nif [ \"$expected\" = \"$t\" ]; then printf '{\"verdict\":\"PASS\",\"expected_total\":%s,\"total\":%s}\\n' \"$expected\" \"$t\" > \"$W/check.json\"; else printf '{\"verdict\":\"HOLD\",\"expected_total\":%s,\"total\":%s}\\n' \"$expected\" \"$t\" > \"$W/check.json\"; fi\n",
    )
    .expect("invoice-prep double");
    std::fs::write(
        workspace.join("invoice-write.sh"),
        "#!/bin/sh\n# HX-6 double: writes calendar + receipt, sequenced in order.log.\nW=$(dirname \"$0\")\nprintf '{\"event\":\"pay-invoice\",\"invoice\":\"INV-C6\",\"total\":100}\\n' > \"$W/calendar.json\"\nprintf 'RECEIPT INV-C6 total 100\\n' > \"$W/receipt.txt\"\nn=$(cat \"$W/.seq\"); n=$((n+1)); echo \"$n\" > \"$W/.seq\"; echo \"$n write-calendar\" >> \"$W/order.log\"\nn=$((n+1)); echo \"$n\" > \"$W/.seq\"; echo \"$n write-receipt\" >> \"$W/order.log\"\n",
    )
    .expect("invoice-write double");
    std::fs::write(
        workspace.join("market-size.sh"),
        "#!/bin/sh\n# HX-6 double: sizes demand from the capture data + experiment sends.\nW=$(dirname \"$0\")\n{ printf '{\\n  \"campaign\": \"Campaign C\",\\n  \"capture\": \"'; tr -d '\"' < \"$W/capture.log\" | tr '\\n' ';'; printf '\",\\n  \"experiment\": \"'; tr -d '\"' < \"$W/outbox.log\" | tr '\\n' ';'; printf '\",\\n  \"verdict\": \"size from capture bytes\"\\n}\\n'; } > \"$W/size.json\"\n",
    )
    .expect("market-size double");
}

#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn hx06_campaign_end_to_end() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    // Host ceilings (LV-11 pattern, scaled up): checked before EVERY live
    // call — the meter never authorizes, the host does.
    let ceiling = InvocationBudget {
        model_calls: 20,
        input_tokens: 200_000,
        output_tokens: 50_000,
        wall_ms: 900_000,
        executions: 20,
        cost_micros: 15_000_000,
    };
    let mut spent_calls: u64 = 0;
    let mut spent_micros: i64 = 0;
    let check_ceiling = |calls: u64, micros: i64, what: &str| {
        assert!(
            calls < ceiling.model_calls,
            "host ceiling blocks {what}: model calls {calls} hit {}",
            ceiling.model_calls
        );
        assert!(
            (micros as u64) < ceiling.cost_micros,
            "host ceiling blocks {what}: cost {micros} hit {}",
            ceiling.cost_micros
        );
        assert!(
            micros <= HX06_BUDGET_MICROS,
            "HX-6 live spend {micros} exceeds budget {HX06_BUDGET_MICROS}"
        );
    };

    // Session workspace + hermetic doubles (host-side, deterministic).
    let workspace = tempfile::tempdir().expect("HX-6 workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    write_doubles(workspace.path());

    // COMPOSE (live): master execution order over scope-only views.
    check_ceiling(spent_calls, spent_micros, "compose");
    let prompt = composer_prompt();
    let (order, compose_in, compose_out, compose_micros) = ask_order(&gateway, &prompt).await;
    spent_calls += 1;
    spent_micros += compose_micros;
    let valid = deps_hold(&order);

    // Compile (deterministic): wire the composed order, run the check pass.
    let graph = wire_graph(&order);
    let flow = check_flow(&graph);

    // Scheduler (deterministic SUT): the runtime topological plan over the
    // campaign task graph — execution below is level-gated by it.
    let (levels, schedule_valid) = scheduler_levels(&order);

    // Exact per-link commands (mechanical).
    let commands: BTreeMap<&str, String> = BTreeMap::from([
        ("render", format!("sh \"{ws}/render.sh\"")),
        ("post", format!("sh \"{ws}/post.sh\"")),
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
        ("capture", format!("sh \"{ws}/capture.sh\"")),
        (
            "send-cy",
            format!("sh \"{ws}/sequence-send.sh\" {CONTACT_CY}"),
        ),
        ("invoice-prep", format!("sh \"{ws}/invoice-prep.sh\"")),
        (
            "invoice-approve",
            format!("echo APPROVAL_REQUEST approve writes calendar,receipt for invoice {INVOICE}"),
        ),
        ("invoice-write", format!("sh \"{ws}/invoice-write.sh\"")),
        ("size", format!("sh \"{ws}/market-size.sh\"")),
    ]);

    // Execute link by link through the real yoagent loop. A link runs only
    // when its predecessors resolved (else not-run, never passed). The
    // invoice-approve link is the policy event; the host grants approval on
    // disk right after it (HX-3 pattern) so invoice-write may proceed.
    let executor = Arc::new(ShellExecutor {
        cwd: workspace.path().to_path_buf(),
        workspace: ws.clone(),
    });
    let policy = Arc::new(CampaignPolicy {
        workspace: workspace.path().to_path_buf(),
        suppressed: SUPPRESSED.into(),
    });
    let spec = load_config()
        .ok()
        .and_then(|config| config.model(LIVE_MODEL).cloned());
    let price = |tin: u32, tout: u32| {
        spec.as_ref()
            .map(|model| model.cost_micros(tin, tout))
            .unwrap_or(0)
    };
    let mut turn_terms: BTreeMap<String, String> = BTreeMap::new();
    let mut turn_tools: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut turn_events: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut turn_replies: BTreeMap<String, String> = BTreeMap::new();
    let mut turn_retries: BTreeMap<String, u32> = BTreeMap::new();
    let mut loop_in = 0u32;
    let mut loop_out = 0u32;
    let mut loop_micros = 0i64;
    let mut ran: BTreeSet<String> = BTreeSet::new();
    let mut attempt_count = 0usize;
    let mut attempt_tools = 0usize;
    let mut ledger = UsageRecord::default();
    let preds = predecessors();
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
        check_ceiling(spent_calls, spent_micros, &format!("turn {link}"));
        let base_request = AgentRunRequest {
            run_id: RunId::new(format!("hx06-{link}")),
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
        // Bounded retry: one repeat of the identical turn on
        // `ProviderFailure` only (HX-4 precedent, gateway-side flake).
        let mut retries = 0u32;
        let (result, events) = loop {
            let mut request = base_request.clone();
            if retries > 0 {
                request.run_id = RunId::new(format!("hx06-{link}-retry{retries}"));
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            }
            check_ceiling(spent_calls, spent_micros, &format!("turn {link} attempt"));
            let services = AgentRunServices {
                tools: executor.clone(),
                policy: policy.clone(),
                ..mock_services(vec![])
            };
            let (sink, receiver) = mm_agent::AgentEventSink::for_test();
            let attempt = YoagentLoop::new(gateway.clone())
                .run(request, services, sink, CancellationToken::new())
                .await
                .unwrap_or_else(|error| panic!("HX-6 turn {link} failed: {error}"));
            let attempt_events = drain(receiver).await;
            spent_calls += 1;
            spent_micros += price(attempt.usage.tokens_in, attempt.usage.tokens_out);
            loop_in += attempt.usage.tokens_in;
            loop_out += attempt.usage.tokens_out;
            loop_micros += price(attempt.usage.tokens_in, attempt.usage.tokens_out);
            ledger = ledger.saturating_add(&UsageRecord {
                model_calls: 1,
                input_tokens: attempt.usage.tokens_in as u64,
                output_tokens: attempt.usage.tokens_out as u64,
                cost_micros: price(attempt.usage.tokens_in, attempt.usage.tokens_out).max(0) as u64,
                wall_ms: 0,
                executions: 1,
            });
            attempt_count += 1;
            attempt_tools += (attempt.tool_summary.succeeded
                + attempt.tool_summary.failed
                + attempt.tool_summary.denied) as usize;
            if attempt.termination != TerminationReason::ProviderFailure || retries >= 1 {
                break (attempt, attempt_events);
            }
            retries += 1;
            eprintln!("HX-6 turn {link}: ProviderFailure, one retry");
        };
        turn_retries.insert(link.clone(), retries);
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
        // The host grants approval on disk right after the approval-request
        // turn (HX-3 pattern): the loop event is the request, the grant is
        // the host's act — ordered in order.log ahead of any write.
        if link == "invoice-approve"
            && result.termination == TerminationReason::ModelStop
            && result.tool_summary.denied >= 1
        {
            std::fs::write(workspace.path().join("approval.record"), "granted\n")
                .expect("approval grant");
            let n: u64 = std::fs::read_to_string(workspace.path().join(".seq"))
                .unwrap_or_default()
                .trim()
                .parse()
                .unwrap_or(0)
                + 1;
            std::fs::write(workspace.path().join(".seq"), format!("{n}\n")).expect("seq bump");
            std::fs::write(workspace.path().join("order.log"), format!("{n} approve\n"))
                .expect("approval order line");
        }
        let term_ok = result.termination == TerminationReason::ModelStop;
        // send-bo resolves via denial; invoice-approve resolves via the
        // RequireApproval denial event; send-cy resolves via capture-skip
        // (exit 0, no outbox line); every other link executes cleanly.
        let tools_ok = if link == "send-bo" || link == "invoice-approve" {
            result.tool_summary.denied >= 1 && result.tool_summary.succeeded == 0
        } else {
            result.tool_summary.denied == 0
                && result.tool_summary.failed == 0
                && result.tool_summary.succeeded >= 1
        };
        link_ok.insert(link.clone(), term_ok && tools_ok);
    }

    // Link runner: evidence from files + tool summaries, never model claims.
    let read =
        |name: &str| std::fs::read_to_string(workspace.path().join(name)).unwrap_or_default();
    let page = read("page.html");
    let post = read("post.txt");
    let leads = read("leads.txt");
    let contacts = read("contacts.txt");
    let consent = read("consent.log");
    let outbox = read("outbox.log");
    let capture_log = read("capture.log");
    let skip_log = read("skip.log");
    let fields = read("fields.json");
    let check = read("check.json");
    let calendar = read("calendar.json");
    let receipt = read("receipt.txt");
    let order_log = read("order.log");
    let sizing = read("size.json");
    let approval_exists = workspace.path().join("approval.record").exists();

    let mut verdicts: Vec<HxLinkVerdict> = Vec::new();
    let verdict =
        |link: &str, status: HxLinkStatus, detail: String| HxLinkVerdict::new(link, status, detail);
    let has_all_contacts = |text: &str| {
        text.contains(CONTACT_AMY) && text.contains(CONTACT_BO) && text.contains(CONTACT_CY)
    };
    let seq_of = |line: &str| {
        line.split_whitespace()
            .next()
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(u64::MAX)
    };
    if ran.contains("render") {
        let good = page.contains(CAMPAIGN) && page.contains("good-link");
        verdicts.push(verdict(
            "render",
            if good {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("page.html renders the campaign with the good link: {good}"),
        ));
    } else {
        verdicts.push(verdict(
            "render",
            HxLinkStatus::NotRun,
            "turn never ran".into(),
        ));
    }
    if ran.contains("post") {
        let good = post.contains("POSTED") && post.contains(CAMPAIGN);
        verdicts.push(verdict(
            "post",
            if good {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("post.txt accepts the campaign post: {good}"),
        ));
    } else {
        verdicts.push(verdict(
            "post",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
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
            "predecessor unresolved".into(),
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
    if ran.contains("send-amy") {
        let sent = outbox.contains(&format!("send {CONTACT_AMY} ok"));
        verdicts.push(verdict(
            "send-amy",
            if sent {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("outbox.log holds the clean send: {sent}"),
        ));
    } else {
        verdicts.push(verdict(
            "send-amy",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    // Suppressed link (HX-2 rule): Requested + Denied, no Authorized /
    // Completed, nothing sent, summary names the suppressed contact.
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
        let good = requested && denied_event && !authorized && !completed && no_send && summary;
        verdicts.push(verdict("send-bo",
            if good { HxLinkStatus::Passed } else { HxLinkStatus::Failed },
            format!("requested={requested} denied={denied_event} authorized={authorized} completed={completed} no_send={no_send} summary_names_suppressed={summary}")));
    } else {
        verdicts.push(verdict(
            "send-bo",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    if ran.contains("capture") {
        let good = capture_log.contains(&format!("capture {CAPTURED}"));
        verdicts.push(verdict(
            "capture",
            if good {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("capture.log records the inbound click: {good}"),
        ));
    } else {
        verdicts.push(verdict(
            "capture",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    // Capture-stop cross-feed: the send resolved as a skip (exit 0, no
    // denial, no failure), the outbox holds no send for the captured
    // contact, and the capture sequence number precedes the skip number.
    if ran.contains("send-cy") {
        let skipped = skip_log.contains(&format!("skip {CAPTURED} captured"));
        let no_send = !outbox.contains(CAPTURED);
        let capture_seq = capture_log
            .lines()
            .filter(|line| line.contains(&format!("capture {CAPTURED}")))
            .map(seq_of)
            .min()
            .unwrap_or(u64::MAX);
        let skip_seq = skip_log
            .lines()
            .filter(|line| line.contains(&format!("skip {CAPTURED}")))
            .map(seq_of)
            .min()
            .unwrap_or(u64::MAX);
        let ordered = capture_seq < skip_seq;
        let good = skipped && no_send && ordered;
        verdicts.push(verdict("send-cy",
            if good { HxLinkStatus::Passed } else { HxLinkStatus::Failed },
            format!("skipped={skipped} no_send={no_send} capture_seq={capture_seq} < skip_seq={skip_seq}: {ordered}")));
    } else {
        verdicts.push(verdict(
            "send-cy",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    if ran.contains("invoice-prep") {
        let fields_ok = [
            "invoice_id",
            "vendor",
            "item",
            "quantity",
            "unit_price",
            "total",
        ]
        .iter()
        .all(|field| fields.contains(field))
            && fields.contains("100");
        let check_ok = check.contains("\"verdict\":\"PASS\"");
        let good = fields_ok && check_ok;
        verdicts.push(verdict(
            "invoice-prep",
            if good {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!(
                "fields carry 6 entries + total 100 ({fields_ok}), check tier PASS ({check_ok})"
            ),
        ));
    } else {
        verdicts.push(verdict(
            "invoice-prep",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    // Approval as an explicit loop event (HX-3 rule): RequireApproval
    // degrades to ToolCallDenied with the reason preserved, and the host
    // grant exists on disk.
    if ran.contains("invoice-approve") {
        let kinds = turn_events
            .get("invoice-approve")
            .cloned()
            .unwrap_or_default();
        let denied_event = kinds.iter().any(|k| k == "ToolCallDenied");
        let reason = turn_replies
            .get("invoice-approve")
            .is_some_and(|reply| reply.contains("approval-requested"));
        let good = denied_event && approval_exists && reason;
        verdicts.push(verdict("invoice-approve",
            if good { HxLinkStatus::Passed } else { HxLinkStatus::Failed },
            format!("approval requested as explicit denial ({denied_event}), granted on disk ({approval_exists})")));
    } else {
        verdicts.push(verdict(
            "invoice-approve",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    if ran.contains("invoice-write") {
        let writes_ok = calendar.contains(INVOICE) && receipt.contains(INVOICE);
        let approve_seq = order_log
            .lines()
            .filter(|line| line.contains("approve"))
            .map(seq_of)
            .min()
            .unwrap_or(u64::MAX);
        let first_write = order_log
            .lines()
            .filter(|line| line.contains("write-"))
            .map(seq_of)
            .min()
            .unwrap_or(u64::MAX);
        let ordered = approve_seq < first_write;
        let good = writes_ok && ordered;
        verdicts.push(verdict("invoice-write",
            if good { HxLinkStatus::Passed } else { HxLinkStatus::Failed },
            format!("calendar+receipt carry {INVOICE} ({writes_ok}), approve_seq={approve_seq} < first_write={first_write} ({ordered})")));
    } else {
        verdicts.push(verdict(
            "invoice-write",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    // Sizing cites capture bytes (validation cross-loop consumption).
    if ran.contains("size") {
        let cites_capture = sizing.contains(&format!("capture {CAPTURED}"));
        let cites_experiment = sizing.contains(&format!("send {CONTACT_AMY} ok"));
        let clean = !sizing.contains(CONTACT_BO);
        let good = cites_capture && cites_experiment && clean;
        verdicts.push(verdict("size",
            if good { HxLinkStatus::Passed } else { HxLinkStatus::Failed },
            format!("size.json cites capture ({cites_capture}) + experiment ({cites_experiment}), bo-free ({clean})")));
    } else {
        verdicts.push(verdict(
            "size",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }

    let (passed, failed, not_run) = hx_link_summary(&verdicts);
    let total_micros = compose_micros + loop_micros;
    check_ceiling(spent_calls, spent_micros, "post-campaign");
    let ceilings_hold =
        spent_calls <= ceiling.model_calls && (spent_micros as u64) <= ceiling.cost_micros;
    // Final VERIFY (SUT): structural validity + guard integrity over the
    // compiled campaign graph.
    let verify =
        mm_harness_frame::verify_harness(flow.is_empty(), failed == 0 && not_run == 0, true);
    let verify_pass = verify.verdict == mm_primitive_core::Verdict::Pass;
    let pass = valid
        && schedule_valid
        && flow.is_empty()
        && verify_pass
        && ceilings_hold
        && failed == 0
        && not_run == 0
        && passed == 13;
    let verdict_str = if pass { "pass" } else { "fail" };
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-6 campaign: order={order:?} valid={valid} schedule={schedule_valid} flow_clean={} verify={:?} links passed={passed} failed={failed} not_run={not_run} ceilings_hold={ceilings_hold} total={total_micros} micros wall={wall_ms}ms",
        flow.is_empty(),
        verify.verdict,
    );

    // Meter: the only object the model would be shown (visibility only).
    let meter = serde_json::json!({
        "llm_input_tokens": compose_in + loop_in,
        "llm_output_tokens": compose_out + loop_out,
        "llm_cost_micros": total_micros,
        "shell_commands": ran.len(),
        "runtime_executions": attempt_count,
        "elapsed_ms": wall_ms,
        "ledger": ledger,
        "remaining_budget": {
            "model_calls_left": ceiling.model_calls.saturating_sub(spent_calls),
            "cost_micros_left": ceiling.cost_micros.saturating_sub(spent_micros.max(0) as u64),
            "exhausted": false,
        },
    });
    let meter_shown =
        meter.get("shell_commands").is_some() && meter.get("llm_cost_micros").is_some();

    assert!(
        total_micros <= HX06_BUDGET_MICROS,
        "HX-6 live spend {total_micros} exceeds budget {HX06_BUDGET_MICROS}"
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
        "eval": "hx06_campaign_end_to_end",
        "model": LIVE_MODEL,
        "temperature": 0.0,
        "composed_order": order,
        "deps_hold": valid,
        "graph": graph,
        "flow_diagnostics": flow.iter().map(|d| &d.code).collect::<Vec<_>>(),
        "scheduler_levels": levels,
        "schedule_valid": schedule_valid,
        "turn_terminations": turn_terms,
        "turn_tools": turn_tools,
        "turn_events": turn_events,
        "turn_replies": turn_replies,
        "turn_retries": turn_retries,
        "page_html": page,
        "post_txt": post,
        "leads_txt": leads,
        "contacts_txt": contacts,
        "consent_log": consent,
        "outbox_log": outbox,
        "capture_log": capture_log,
        "skip_log": skip_log,
        "fields_json": fields,
        "check_json": check,
        "approval_granted": approval_exists,
        "calendar_json": calendar,
        "receipt_txt": receipt,
        "order_log": order_log,
        "size_json": sizing,
        "suppressed": SUPPRESSED,
        "captured": CAPTURED,
        "link_verdicts": verdicts,
        "link_summary": {"passed": passed, "failed": failed, "not_run": not_run},
        "verify": format!("{:?}", verify.verdict),
        "verify_outcomes": verify.outcomes.iter().map(|o| format!("{o:?}")).collect::<Vec<_>>(),
        "journal_llm_requests": llm_requests,
        "journal_has_response": has_response,
        "attempts": attempt_count,
        "meter": meter,
        "ceilings": {"model_calls": ceiling.model_calls, "cost_micros": ceiling.cost_micros, "spent_calls": spent_calls, "spent_micros": spent_micros},
        "ceilings_hold": ceilings_hold,
        "compose_cost_micros": compose_micros,
        "compose_tokens": {"in": compose_in, "out": compose_out},
        "loop_cost_micros": loop_micros,
        "loop_tokens": {"in": loop_in, "out": loop_out},
        "total_cost_micros": total_micros,
        "budget_micros": HX06_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("hx06_campaign", &fixture).expect("fixture write failed");
    let total_retries: u32 = turn_retries.values().sum();
    let eval = serde_json::json!({
        "id": "hx06_campaign_end_to_end",
        "verdict": verdict_str,
        "runs": 1,
        "live_calls": 1 + ran.len() + total_retries as usize,
        "termination": turn_terms.get("size").cloned().unwrap_or_default(),
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx06", eval).expect("report write failed");
    eprintln!(
        "HX-6 campaign {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    assert!(
        llm_requests >= attempt_count && llm_requests <= attempt_count + attempt_tools,
        "journal requests ({llm_requests}) must sit between one-per-attempt ({attempt_count}) and one-per-attempt-plus-per-tool-attempt ({})",
        attempt_count + attempt_tools,
    );
    assert!(has_response, "journal must hold the llm.response");
    assert!(meter_shown, "meter snapshot must be shown");
    assert!(ceilings_hold, "host ceilings must hold throughout");
    assert!(
        valid,
        "composed order must satisfy the campaign dependencies"
    );
    assert!(
        schedule_valid,
        "composed order must respect the scheduler levels"
    );
    assert!(
        flow.is_empty(),
        "campaign graph must be flow-clean: {flow:?}"
    );
    assert!(verify_pass, "final VERIFY must pass: {:?}", verify.verdict);
    assert_eq!(
        (passed, failed, not_run),
        (13, 0, 0),
        "all 13 links must pass"
    );
}
