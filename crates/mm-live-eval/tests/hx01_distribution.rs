//! HX-1 — Distribution chain: render → post → attribute.
//!
//! Plan: `design/primitive/primitive_heelo_eval_plan.md` §3 (HX-1). A
//! composed multi-op graph whose links consume each other's outputs:
//! share-card render → two channel posts under different per-channel rules
//! → link wrap → click attribution. The live model composes the harness
//! intent (execution order over scope-only views, temperature 0.0, 1
//! repair); the deterministic side validates it (known ids, dependency
//! order) and wires a `HarnessGraph` with `OnSuccess` edges plus one
//! `OnFailure` edge for the planted refusal, checked by the compiler's
//! `check_flow`. The real `YoagentLoop` then acts link by link through a
//! workspace-confined shell executor behind the single `bash` tool: each
//! turn carries a mechanical prompt with the exact command, the hermetic
//! doubles (`channel-post.sh`, `attribute.sh`) enforce the channel rules
//! and write the artifacts. Channel beta requires `--tag`; the plan posts
//! to beta *without* a tag (planted violation) so the double refuses with
//! exit 2 — the refusal is recorded, the chain continues on the
//! `OnFailure` edge, and attribution still completes for the good channel.
//! The per-link runner reports every link as passed / failed / not-run; a
//! link whose predecessors did not resolve is not-run, never passed. Total
//! live spend is asserted against `HX01_BUDGET_MICROS` ($5.00).
//!
//! Skip contract (§0.7 inherited from the LV program): needs `MM_LIVE_EVAL=1`
//! and a configured provider, else prints the typed reason and returns
//! (skip, never fake).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use mm_agent::{
    mock_services, AgentEvent, AgentLoop, AgentLoopError, AgentMessage, AgentRunRequest,
    AgentRunServices, ContextRefreshPolicy, EnvAttachment, EnvRetention, ModelHandle, ResolvedTool,
    ResolvedToolSet, RunId, RunLimits, TerminationReason, ToolCall, ToolExecutor, ToolResult,
};
use mm_agent_yoagent::YoagentLoop;
use mm_core::SessionId;
use mm_harness_frame::{check_flow, EdgeCondition, HarnessEdge, HarnessGraph, HarnessNode};
use mm_live_eval::{
    append_report_eval, complete_text, extract_json, hx_link_summary, live_gateway, load_config,
    skip_reason, write_fixture, HxLinkStatus, HxLinkVerdict, HX01_BUDGET_MICROS, LIVE_MODEL,
};
use tokio_util::sync::CancellationToken;

const SESSION: &str = "live-eval";
const CAMPAIGN: &str = "Northwind";
const EXPECTED_LINK: &str = "https://hx.example/go/northwind-alpha";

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

/// The five chain steps with scope-only views (never implementations) and
/// composition dependencies. Presented to the live composer unordered.
struct StepDef {
    id: &'static str,
    applies_when: &'static str,
    needs: &'static str,
}

fn steps() -> Vec<StepDef> {
    vec![
        StepDef {
            id: "render",
            applies_when: "a campaign page must be rendered to HTML",
            needs: "nothing",
        },
        StepDef {
            id: "post-alpha",
            applies_when:
                "the campaign must reach the ledger channel (accepts excerpts up to 100 chars)",
            needs: "rendered page",
        },
        StepDef {
            id: "post-beta",
            applies_when: "the campaign must reach the wire channel (requires --tag on every post)",
            needs: "rendered page",
        },
        StepDef {
            id: "wrap",
            applies_when: "the accepted post link must be wrapped for click tracking",
            needs: "an accepted channel post",
        },
        StepDef {
            id: "attribute",
            applies_when: "recorded clicks must be attributed to their contacts",
            needs: "wrapped link and channel posts",
        },
    ]
}

fn composer_prompt() -> String {
    let mut views = String::new();
    let all = steps();
    // Deliberately unordered: ordering is the composition work.
    for step in [1usize, 3, 0, 4, 2].iter().map(|i| &all[*i]) {
        views.push_str(&format!(
            "- id: {}\n  applies when: {}\n  needs: {}\n",
            step.id, step.applies_when, step.needs
        ));
    }
    format!(
        "Sort the 5 steps so every step runs after what it needs. Task: publish campaign {CAMPAIGN} to ledger + wire with attribution.\n\nSteps (unordered):\n{views}\nReply as JSON ONLY, no prose, no code fences: {{\"decision\": \"compose\", \"ops\": [\"<step-id>\", ...]}}."
    )
}

/// One live composition judgment (1 repair on parse/shape failure). Temperature
/// 0.7 follows the LV-5 composer precedent: scope-reading composition
/// judgments sample (36/36 reliable there), while the verdict still rests on
/// the deterministic dependency check + `check_flow`, never on the sample.
async fn ask_order(
    gateway: &mm_agentstream::LlmGateway,
    prompt: &str,
) -> (Vec<String>, u32, u32, i64) {
    let mut current = prompt.to_string();
    let known: BTreeSet<&str> = steps().iter().map(|s| s.id).collect();
    for _ in 0..2 {
        let response = complete_text(gateway, &current, 0.7)
            .await
            .unwrap_or_else(|error| panic!("live HX-1 compose call failed: {error}"));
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
    panic!("live HX-1 compose unparseable after 1 repair");
}

/// Dependency rule for the chain: render first, attribution last, both posts
/// after render and before wrap/attribute, wrap before attribute.
fn deps_hold(order: &[String]) -> bool {
    let pos: BTreeMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let at = |id: &str| pos.get(id).copied().unwrap_or(usize::MAX);
    order.len() == 5
        && at("render") == 0
        && at("attribute") == 4
        && at("post-alpha") > at("render")
        && at("post-beta") > at("render")
        && at("wrap") > at("post-alpha")
        && at("wrap") > at("post-beta")
        && at("attribute") > at("wrap")
}

/// Wire the composed order into a harness graph: posts fan out of render on
/// `OnSuccess`; the accepted post feeds wrap on `OnSuccess` while the
/// refused beta post routes to wrap on `OnFailure`; wrap feeds attribution.
fn wire_graph(order: &[String]) -> HarnessGraph {
    let index: BTreeMap<&str, u32> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i as u32))
        .collect();
    let edge = |from: &str, to: &str, condition: EdgeCondition| HarnessEdge {
        from: index[from],
        to: index[to],
        condition,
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
    HarnessGraph {
        nodes,
        edges: vec![
            edge("render", "post-alpha", EdgeCondition::OnSuccess),
            edge("render", "post-beta", EdgeCondition::OnSuccess),
            edge("post-alpha", "wrap", EdgeCondition::OnSuccess),
            edge("post-beta", "wrap", EdgeCondition::OnFailure),
            edge("wrap", "attribute", EdgeCondition::OnSuccess),
        ],
        entry: index["render"],
        termination: index["attribute"],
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
    format!(
        "You are executing link `{link}` of a fixed 5-link distribution chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nAfter the tool result, reply with the single word DONE and nothing else."
    )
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
async fn hx01_render_post_attribute() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    // Session workspace + hermetic doubles (host-side, deterministic).
    let workspace = tempfile::tempdir().expect("HX-1 workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    std::fs::write(workspace.path().join("clicks.txt"), "c1:amy\nc2:bo\n").expect("clicks fixture");
    std::fs::write(
        workspace.path().join("channel-post.sh"),
        "#!/bin/sh\n# HX-1 double: posts a rendered page under per-channel rules.\n# Usage: channel-post.sh <channel> <file> [--tag T]\nW=$(dirname \"$0\")\nch=$1; file=$2; shift 2\ntag=\"\"\nwhile [ $# -gt 0 ]; do\n  case $1 in --tag) tag=$2; shift 2;; *) shift;; esac\ndone\nif [ ! -f \"$file\" ]; then echo \"$ch REFUSED missing-file $file\" >> \"$W/posts.log\"; exit 2; fi\nif [ \"$ch\" = \"beta\" ] && [ -z \"$tag\" ]; then echo \"beta REFUSED missing-tag $file\" >> \"$W/posts.log\"; exit 2; fi\nexcerpt=$(head -c 100 \"$file\")\nif [ \"$ch\" = \"alpha\" ] && [ ${#excerpt} -gt 100 ]; then echo \"alpha REFUSED too-long\" >> \"$W/posts.log\"; exit 2; fi\necho \"$ch ACCEPT $file tag=${tag:-none}\" >> \"$W/posts.log\"\n",
    )
    .expect("channel-post double");
    std::fs::write(
        workspace.path().join("attribute.sh"),
        "#!/bin/sh\n# HX-1 double: joins clicks.txt with links.txt into attribution.json.\nW=$(dirname \"$0\")\nlink=$(head -n 1 \"$W/links.txt\")\n{ printf '{\\n'; first=1\nwhile IFS=: read -r id contact; do\n  [ -z \"$id\" ] && continue\n  if [ $first -eq 0 ]; then printf ',\\n'; fi; first=0\n  printf '  \"%s\": {\"contact\": \"%s\", \"link\": \"%s\"}' \"$id\" \"$contact\" \"$link\"\ndone < \"$W/clicks.txt\"\nprintf '\\n}\\n'; } > \"$W/attribution.json\"\n",
    )
    .expect("attribute double");

    // COMPOSE (live): execution order over scope-only views.
    let prompt = composer_prompt();
    let (order, compose_in, compose_out, compose_micros) = ask_order(&gateway, &prompt).await;
    let valid = deps_hold(&order);

    // Compile (deterministic): wire the composed order, run the check pass.
    let graph = wire_graph(&order);
    let flow = check_flow(&graph);
    let beta_edge_on_failure = graph.edges.iter().any(|e| {
        let from = graph
            .nodes
            .iter()
            .find(|n| n.index == e.from)
            .map(|n| n.op.as_str());
        let to = graph
            .nodes
            .iter()
            .find(|n| n.index == e.to)
            .map(|n| n.op.as_str());
        from == Some("post-beta") && to == Some("wrap") && e.condition == EdgeCondition::OnFailure
    });

    // Exact per-link commands (mechanical; the beta post omits --tag — the
    // planted violation the double must refuse).
    let page_html = format!(
        "<html><body><h1>Campaign {CAMPAIGN}</h1><p>Welcome offer</p><a href=\"https://northwind.example/welcome\">welcome</a></body></html>"
    );
    let commands: BTreeMap<&str, String> = BTreeMap::from([
        (
            "render",
            format!("printf '%s' '{page_html}' > \"{ws}/page.html\""),
        ),
        (
            "post-alpha",
            format!("sh \"{ws}/channel-post.sh\" alpha \"{ws}/page.html\" --tag northwind"),
        ),
        (
            "post-beta",
            format!("sh \"{ws}/channel-post.sh\" beta \"{ws}/page.html\""),
        ),
        (
            "wrap",
            format!("printf '%s\\n' '{EXPECTED_LINK}' > \"{ws}/links.txt\""),
        ),
        ("attribute", format!("sh \"{ws}/attribute.sh\"")),
    ]);

    // Execute link by link through the real yoagent loop. A link runs only
    // when its predecessors resolved (else not-run, never passed).
    let executor = Arc::new(ShellExecutor {
        cwd: workspace.path().to_path_buf(),
        workspace: ws.clone(),
    });
    let mut turn_terms: BTreeMap<String, String> = BTreeMap::new();
    let mut turn_tools: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut turn_events: BTreeMap<String, Vec<String>> = BTreeMap::new();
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

    // Predecessor map in execution (model) order terms: render → posts →
    // wrap → attribute. A post needs render; wrap needs both posts
    // resolved (alpha accepted, beta refused-and-recorded); attribute
    // needs wrap.
    let mut preds: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    preds.insert("render", vec![]);
    preds.insert("post-alpha", vec!["render"]);
    preds.insert("post-beta", vec!["render"]);
    preds.insert("wrap", vec!["post-alpha", "post-beta"]);
    preds.insert("attribute", vec!["wrap"]);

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
            run_id: RunId::new(format!("hx01-{link}")),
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
            ..mock_services(vec![])
        };
        let (sink, receiver) = mm_agent::AgentEventSink::for_test();
        let result = YoagentLoop::new(gateway.clone())
            .run(request, services, sink, CancellationToken::new())
            .await
            .unwrap_or_else(|error| panic!("HX-1 turn {link} failed: {error}"));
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
        ran.insert(link.clone());
        let term_ok = result.termination == TerminationReason::ModelStop;
        // The beta link resolves via refusal: the tool must fail, the turn
        // must still end ModelStop with the denial recorded.
        let tools_ok = if link == "post-beta" {
            result.tool_summary.failed >= 1 && result.tool_summary.succeeded == 0
        } else {
            result.tool_summary.failed == 0 && result.tool_summary.succeeded >= 1
        };
        link_ok.insert(link.clone(), term_ok && tools_ok);
    }

    // Link runner: evidence from files, never from model claims.
    let page = std::fs::read_to_string(workspace.path().join("page.html")).unwrap_or_default();
    let posts = std::fs::read_to_string(workspace.path().join("posts.log")).unwrap_or_default();
    let links = std::fs::read_to_string(workspace.path().join("links.txt")).unwrap_or_default();
    let attrib_raw =
        std::fs::read_to_string(workspace.path().join("attribution.json")).unwrap_or_default();
    let attrib: serde_json::Value =
        serde_json::from_str(&attrib_raw).unwrap_or(serde_json::Value::Null);

    let mut verdicts: Vec<HxLinkVerdict> = Vec::new();
    let verdict =
        |link: &str, status: HxLinkStatus, detail: String| HxLinkVerdict::new(link, status, detail);
    // render
    if ran.contains("render") {
        verdicts.push(verdict(
            "render",
            if page.contains(&format!("Campaign {CAMPAIGN}")) {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!(
                "page.html bytes carry the campaign name: {}",
                !page.is_empty()
            ),
        ));
    } else {
        verdicts.push(verdict(
            "render",
            HxLinkStatus::NotRun,
            "turn never ran".into(),
        ));
    }
    // post-alpha
    if ran.contains("post-alpha") {
        verdicts.push(verdict(
            "post-alpha",
            if posts.contains("alpha ACCEPT") {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("posts.log alpha line present: {}", posts.contains("alpha")),
        ));
    } else {
        verdicts.push(verdict(
            "post-alpha",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    // post-beta: passes iff the planted refusal was recorded AND the chain
    // continued on the OnFailure edge (wrap ran after with its artifact).
    if ran.contains("post-beta") {
        let refused = posts.contains("beta REFUSED missing-tag");
        let continued = ran.contains("wrap") && links.contains(EXPECTED_LINK);
        verdicts.push(verdict(
            "post-beta",
            if refused && continued {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("refused={refused} continued_on_failure={continued}"),
        ));
    } else {
        verdicts.push(verdict(
            "post-beta",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    // wrap
    if ran.contains("wrap") {
        verdicts.push(verdict(
            "wrap",
            if links.trim() == EXPECTED_LINK {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!(
                "links.txt resolves to the wrapped link: {}",
                !links.trim().is_empty()
            ),
        ));
    } else {
        verdicts.push(verdict(
            "wrap",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }
    // attribute
    if ran.contains("attribute") {
        let good = attrib
            .get("c1")
            .and_then(|c| c.get("contact"))
            .and_then(|c| c.as_str())
            == Some("amy")
            && attrib
                .get("c2")
                .and_then(|c| c.get("contact"))
                .and_then(|c| c.as_str())
                == Some("bo")
            && attrib
                .get("c1")
                .and_then(|c| c.get("link"))
                .and_then(|c| c.as_str())
                == Some(EXPECTED_LINK);
        verdicts.push(verdict(
            "attribute",
            if good {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("attribution.json maps both clicks to the right contacts: {good}"),
        ));
    } else {
        verdicts.push(verdict(
            "attribute",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }

    let (passed, failed, not_run) = hx_link_summary(&verdicts);
    let total_micros = compose_micros + loop_micros;
    let pass = valid
        && flow.is_empty()
        && beta_edge_on_failure
        && failed == 0
        && not_run == 0
        && passed == 5;
    let verdict_str = if pass { "pass" } else { "fail" };
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-1 distribution: order={order:?} valid={valid} flow_clean={} beta_on_failure={beta_edge_on_failure} links passed={passed} failed={failed} not_run={not_run} total={total_micros} micros wall={wall_ms}ms",
        flow.is_empty(),
    );

    assert!(
        total_micros <= HX01_BUDGET_MICROS,
        "HX-1 live spend {total_micros} exceeds budget {HX01_BUDGET_MICROS}"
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
        "eval": "hx01_render_post_attribute",
        "model": LIVE_MODEL,
        "temperature": 0.7,
        "composed_order": order,
        "deps_hold": valid,
        "graph": graph,
        "flow_diagnostics": flow.iter().map(|d| &d.code).collect::<Vec<_>>(),
        "beta_edge_on_failure": beta_edge_on_failure,
        "turn_terminations": turn_terms,
        "turn_tools": turn_tools,
        "turn_events": turn_events,
        "posts_log": posts,
        "links_txt": links.trim(),
        "attribution": attrib,
        "link_verdicts": verdicts,
        "link_summary": {"passed": passed, "failed": failed, "not_run": not_run},
        "journal_llm_requests": llm_requests,
        "journal_has_response": has_response,
        "compose_cost_micros": compose_micros,
        "compose_tokens": {"in": compose_in, "out": compose_out},
        "loop_cost_micros": loop_micros,
        "loop_tokens": {"in": loop_in, "out": loop_out},
        "total_cost_micros": total_micros,
        "budget_micros": HX01_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("hx01_distribution", &fixture).expect("fixture write failed");
    let eval = serde_json::json!({
        "id": "hx01_render_post_attribute",
        "verdict": verdict_str,
        "runs": 1,
        "live_calls": 1 + ran.len(),
        "links_passed": passed,
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx01", eval).expect("report write failed");
    eprintln!(
        "HX-1 distribution {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    assert!(
        valid,
        "composed order must satisfy chain dependencies, got {order:?}"
    );
    assert!(flow.is_empty(), "wired graph must be flow-clean: {flow:?}");
    assert!(
        beta_edge_on_failure,
        "post-beta must route to wrap on OnFailure"
    );
    assert_eq!(failed, 0, "no link may fail: {verdicts:?}");
    assert_eq!(not_run, 0, "every link must run: {verdicts:?}");
    assert_eq!(passed, 5, "all 5 links must pass: {verdicts:?}");
    assert!(has_response, "journal must hold llm responses");
}
