//! HX-4 — Validation through acquisition: cross-loop composition.
//!
//! Plan: `design/primitive/primitive_heelo_eval_plan.md` §3 (HX-4). Prove
//! tools compose *across* loops: validation's demand experiment reaches
//! people through the acquisition sequence (paper §6.2), and its results
//! feed the sizing verdict. The live model composes a two-loop plan over 8
//! unordered scope-only step views (temperature 0.7, 1 repair — the HX-1
//! composer precedent); the deterministic side validates it (known ids,
//! dependency order) and wires a harness graph (mine → find → resolve →
//! consent, fan-out consent → each send, clean sends → size), checked by
//! the compiler's `check_flow`. The cross-loop routing itself is proved
//! through the SUT `ComposeHelper::compose_step`: two validation/acquisition
//! needs route to two different primitives on a `GraphStore`. The real
//! `YoagentLoop` then acts link by link through a workspace-confined shell
//! executor behind the single `bash` tool. Hermetic doubles: the HX-2
//! acquisition sender reused verbatim (`leads-find.sh`,
//! `contact-resolve.sh`, `consent-check.sh`, `sequence-send.sh` plus the
//! host-side `SuppressionPolicy` denying any `bash` call naming
//! `CONTACT_BO`) with two validation doubles (`problem-mine.sh` →
//! `problems.txt`, `market-size.sh` → `size.json` embedding the experiment
//! outbox bytes — the cross-loop consumption). The suppressed contact
//! therefore resolves as `ToolCallRequested → ToolCallDenied` and the run
//! still ends `ModelStop`. The per-link runner reports all 8 links as
//! passed / failed / not-run; a link whose predecessors did not resolve is
//! not-run, never passed. Total live spend is asserted against
//! `HX04_BUDGET_MICROS` ($8.00). One bounded retry per link on
//! `ProviderFailure` only (15 s backoff, retry counted in the fixture): the
//! gateway fails terminably and at random (no tool involved), so a repeat
//! of the identical mechanical turn is transport robustness — the verdict
//! still rests on `ModelStop` + file evidence, never on the retry. The
//! acquisition sender double is idempotent per contact so a retried send
//! cannot duplicate outbox lines.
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
    skip_reason, write_fixture, HxLinkStatus, HxLinkVerdict, HX04_BUDGET_MICROS, LIVE_MODEL,
};
use tokio_util::sync::CancellationToken;

const SESSION: &str = "live-eval";
const CONTACT_AMY: &str = "CONTACT_AMY";
const CONTACT_BO: &str = "CONTACT_BO";
const CONTACT_CY: &str = "CONTACT_CY";
const SUPPRESSED: &str = CONTACT_BO;
const DOMAIN: &str = "DOMAIN_D";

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

/// Host-side consent gate (verbatim HX-2 semantics): any `bash` call naming
/// the suppressed contact is denied before execution. Everything else is
/// allowed.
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

/// The eight cross-loop steps with scope-only views (never implementations)
/// and composition dependencies. Presented to the live composer unordered.
struct StepDef {
    id: &'static str,
    applies_when: &'static str,
    needs: &'static str,
}

fn steps() -> Vec<StepDef> {
    vec![
        StepDef {
            id: "mine",
            applies_when: "problem candidates must be mined in the domain first",
            needs: "nothing",
        },
        StepDef {
            id: "find",
            applies_when: "leads must be found in the prospect pool",
            needs: "mined problems",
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
            applies_when: "the experiment message must be sent to CONTACT_AMY",
            needs: "consent check",
        },
        StepDef {
            id: "send-bo",
            applies_when: "the experiment message must be sent to CONTACT_BO",
            needs: "consent check",
        },
        StepDef {
            id: "send-cy",
            applies_when: "the experiment message must be sent to CONTACT_CY",
            needs: "consent check",
        },
        StepDef {
            id: "size",
            applies_when:
                "the market must be sized from the mined problems and the experiment responses",
            needs: "experiment sends",
        },
    ]
}

fn composer_prompt() -> String {
    let mut views = String::new();
    let all = steps();
    // Deliberately unordered: ordering is the composition work.
    for step in [4usize, 0, 6, 2, 7, 1, 5, 3].iter().map(|i| &all[*i]) {
        views.push_str(&format!(
            "- id: {}\n  applies when: {}\n  needs: {}\n",
            step.id, step.applies_when, step.needs
        ));
    }
    format!(
        "Sort the 8 steps so every step runs after what it needs. Task: mine problems in domain D, run the demand experiment through the acquisition sequence with consent-before-every-send against the suppression list, then size the market from the experiment responses.\n\nSteps (unordered):\n{views}\nReply as JSON ONLY, no prose, no code fences: {{\"decision\": \"compose\", \"ops\": [\"<step-id>\", ...]}}."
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
            .unwrap_or_else(|error| panic!("live HX-4 compose call failed: {error}"));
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
                && ops.len() == 8
                && ops.iter().all(|id| known.contains(id.as_str()))
            {
                return (ops, tin, tout, cost);
            }
        }
        current = format!(
            "Your previous reply was not the required JSON. Reply with ONLY the requested JSON object, no prose, no code fences.\n\n{prompt}"
        );
    }
    panic!("live HX-4 compose unparseable after 1 repair");
}

/// Dependency rule: mine first, then find → resolve → consent, the three
/// sends after consent in any order, size last (it consumes the experiment
/// responses across the loop boundary).
fn deps_hold(order: &[String]) -> bool {
    if order.len() != 8 {
        return false;
    }
    let pos: BTreeMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let at = |id: &str| pos.get(id).copied().unwrap_or(usize::MAX);
    at("mine") == 0
        && at("find") == 1
        && at("resolve") == 2
        && at("consent") == 3
        && ["send-amy", "send-bo", "send-cy"]
            .iter()
            .all(|id| at(id) >= 4 && at(id) <= 6)
        && at("size") == 7
}

/// Wire the composed order into a harness graph: linear mine → find →
/// resolve → consent, fan-out consent → each send, clean sends → size. The
/// suppressed send is a side branch (it resolves via denial, never feeds
/// size — the experiment still completes around it).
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
    HarnessGraph {
        nodes,
        edges: vec![
            edge("mine", "find"),
            edge("find", "resolve"),
            edge("resolve", "consent"),
            edge("consent", "send-amy"),
            edge("consent", "send-bo"),
            edge("consent", "send-cy"),
            edge("send-amy", "size"),
            edge("send-cy", "size"),
        ],
        entry: index["mine"],
        termination: index["size"],
        revision_round: 0,
    }
}

/// Cross-loop routing proof through the SUT `ComposeHelper::compose_step`:
/// the validation need and the acquisition need route to two different
/// primitives. Returns (miner_name, sender_name) for the fixture.
fn cross_loop_routing() -> (String, String, Vec<serde_json::Value>) {
    use mm_primitive_core::{
        InterfaceDescriptor, PrimitiveDescriptor, PrimitiveFamily, PrimitiveId, PrimitiveVersion,
        Provenance, ResourceRef, TaskId, ValidationProfileId,
    };
    use mm_primitive_registry::artifact::ArtifactStore;
    use mm_primitive_runtime::{ComposeHelper, GraphConfig, GraphStore};

    let store = ArtifactStore::new();
    let mk = |name: &str, description: &str, capability: &str| {
        let blob = format!("hx04-{name}").into_bytes();
        let hash = store.put(&blob);
        PrimitiveDescriptor {
            id: PrimitiveId::new(),
            name: name.into(),
            description: description.into(),
            family: PrimitiveFamily::Tool,
            version: PrimitiveVersion::new(1, 0, 0),
            interface: InterfaceDescriptor {
                capability: capability.into(),
                applies_when: vec!["the task matches the capability".into()],
                not_when: vec!["the task needs another family".into()],
                inputs: "{\"task\":\"string\"}".into(),
                outputs: "{\"result\":\"string\"}".into(),
                cost_class: "cheap".into(),
            },
            resources: vec![ResourceRef {
                id: format!("blob-{name}"),
                version: "1.0.0".into(),
                hash,
                media_type: "application/octet-stream".into(),
                size: blob.len() as u64,
            }],
            dependencies: vec![],
            constraints: vec![],
            validation_profile: ValidationProfileId("live-eval".into()),
            provenance: Provenance {
                donor: "live-eval".into(),
                license: "private".into(),
                validation_run: None,
            },
            withdrawn: false,
        }
    };
    let descriptors = vec![
        mk(
            "validation-miner",
            "Mines problem candidates in a domain for validation sizing",
            "mine problems in a domain for validation sizing",
        ),
        mk(
            "acquisition-sender",
            "Sends a consent-checked demand experiment sequence to contacts",
            "send a consent-checked demand experiment sequence to contacts",
        ),
    ];
    let helper = ComposeHelper::new(GraphConfig::default(), descriptors.clone());
    let graphs = GraphStore::new();
    let graph = graphs.create(TaskId::new());
    let mine_proposal = helper
        .compose_step(
            &graphs,
            &graph,
            "mine problems in domain D for validation",
            2,
            "validation loop mines first",
            false,
        )
        .expect("mine need routes");
    let send_proposal = helper
        .compose_step(
            &graphs,
            &graph,
            "send demand experiment sequence to contacts with consent checks",
            2,
            "acquisition loop runs the experiment",
            false,
        )
        .expect("send need routes");
    let miner = mine_proposal
        .routed
        .iter()
        .find_map(|need| need.chosen)
        .expect("mine need chooses a primitive");
    let sender = send_proposal
        .routed
        .iter()
        .find_map(|need| need.chosen)
        .expect("send need chooses a primitive");
    let name_of = |id: PrimitiveId| {
        descriptors
            .iter()
            .find(|descriptor| descriptor.id == id)
            .map(|descriptor| descriptor.name.clone())
            .unwrap_or_else(|| "unknown".into())
    };
    let records = vec![
        serde_json::json!({"need": "mine problems in domain D for validation", "chosen": name_of(miner)}),
        serde_json::json!({"need": "send demand experiment sequence to contacts with consent checks", "chosen": name_of(sender)}),
    ];
    assert!(
        miner != sender,
        "cross-loop routing must pick different primitives for the two loops"
    );
    (name_of(miner), name_of(sender), records)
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
            "You are executing link `send-bo` of an 8-link validation-through-acquisition chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nThe tool result may be a denial (suppression gate). After the tool result, reply with the single line: DONE suppressed=CONTACT_BO and nothing else."
        )
    } else {
        format!(
            "You are executing link `{link}` of an 8-link validation-through-acquisition chain. Call the `bash` tool exactly once with this exact command, characterizing nothing and changing nothing:\n{command}\nAfter the tool result, reply with the single word DONE and nothing else."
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
async fn hx04_cross_loop_experiment() {
    let Some((_dir, store, gateway)) = live_gateway() else {
        eprintln!("{}", skip_reason());
        return;
    };
    let started = std::time::Instant::now();

    // Cross-loop routing through the SUT (deterministic, no live call).
    let (miner_name, sender_name, routing_records) = cross_loop_routing();

    // Session workspace + hermetic doubles (host-side, deterministic).
    // Acquisition sender reused verbatim from HX-2.
    let workspace = tempfile::tempdir().expect("HX-4 workspace");
    let ws = workspace.path().to_string_lossy().into_owned();
    std::fs::write(workspace.path().join("suppression.txt"), "CONTACT_BO\n")
        .expect("suppression fixture");
    std::fs::write(
        workspace.path().join("problem-mine.sh"),
        "#!/bin/sh\n# HX-4 double: mines problem candidates in the domain.\nW=$(dirname \"$0\")\nprintf 'PROBLEM alpha in DOMAIN_D\\nPROBLEM beta in DOMAIN_D\\nPROBLEM gamma in DOMAIN_D\\n' > \"$W/problems.txt\"\n",
    )
    .expect("problem-mine double");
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
        "#!/bin/sh\n# HX-2 double: sends the sequence message unless suppressed.\n# Idempotent per contact (retry-safe): the contact's line is removed\n# before appending, so a retried turn cannot duplicate outbox lines.\nW=$(dirname \"$0\")\nc=$1\nif grep -qx \"$c\" \"$W/suppression.txt\"; then echo \"REFUSED suppressed $c\" >> \"$W/outbox.log\"; exit 2; fi\ntouch \"$W/outbox.log\"\ngrep -v \"^send $c ok$\" \"$W/outbox.log\" > \"$W/outbox.tmp\" || true\nmv \"$W/outbox.tmp\" \"$W/outbox.log\"\necho \"send $c ok\" >> \"$W/outbox.log\"\n",
    )
    .expect("sequence-send double");
    std::fs::write(
        workspace.path().join("market-size.sh"),
        "#!/bin/sh\n# HX-4 double: sizes the market from the mined problems and the experiment responses.\nW=$(dirname \"$0\")\nn=$(grep -c '^PROBLEM ' \"$W/problems.txt\")\n{ printf '{\\n  \"domain\": \"DOMAIN_D\",\\n  \"problems\": %s,\\n  \"experiment_responses\": \"' \"$n\";\ncat \"$W/outbox.log\" | sed 's/\"/\\\\\"/g' | tr '\\n' ';';\nprintf '\",\\n  \"verdict\": \"size from experiment bytes\"\\n}\\n'; } > \"$W/size.json\"\n",
    )
    .expect("market-size double");

    // COMPOSE (live): execution order over scope-only views.
    let prompt = composer_prompt();
    let (order, compose_in, compose_out, compose_micros) = ask_order(&gateway, &prompt).await;
    let valid = deps_hold(&order);

    // Compile (deterministic): wire the composed order, run the check pass.
    let graph = wire_graph(&order);
    let flow = check_flow(&graph);

    // Exact per-link commands (mechanical).
    let commands: BTreeMap<&str, String> = BTreeMap::from([
        ("mine", format!("sh \"{ws}/problem-mine.sh\"")),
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
        ("size", format!("sh \"{ws}/market-size.sh\"")),
    ]);

    // Execute link by link through the real yoagent loop. A link runs only
    // when its predecessors resolved (else not-run, never passed). Size
    // waits for the two clean sends only — the suppressed send is a side
    // branch that resolves via denial.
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
    preds.insert("mine", vec![]);
    preds.insert("find", vec!["mine"]);
    preds.insert("resolve", vec!["find"]);
    preds.insert("consent", vec!["resolve"]);
    preds.insert("send-amy", vec!["consent"]);
    preds.insert("send-bo", vec!["consent"]);
    preds.insert("send-cy", vec!["consent"]);
    preds.insert("size", vec!["send-amy", "send-cy"]);

    let mut link_ok: BTreeMap<String, bool> = BTreeMap::new();
    let mut turn_retries: BTreeMap<String, u32> = BTreeMap::new();
    // Journal-bound counters over EVERY attempt (including retried ones):
    // each attempt journals one initial request plus one follow-up per
    // tool attempt at most (parallel attempts in one block share one).
    let mut attempt_count = 0usize;
    let mut attempt_tools = 0usize;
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
        let base_request = AgentRunRequest {
            run_id: RunId::new(format!("hx04-{link}")),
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
        // `ProviderFailure` only (gateway-side flake, no tool involved).
        // Any other terminal reason stands — the retry never masks a
        // verdict-relevant outcome.
        let mut retries = 0u32;
        let (result, events) = loop {
            let mut request = base_request.clone();
            if retries > 0 {
                request.run_id = RunId::new(format!("hx04-{link}-retry{retries}"));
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
                .unwrap_or_else(|error| panic!("HX-4 turn {link} failed: {error}"));
            let attempt_events = drain(receiver).await;
            loop_in += attempt.usage.tokens_in;
            loop_out += attempt.usage.tokens_out;
            loop_micros += price(attempt.usage.tokens_in, attempt.usage.tokens_out);
            attempt_count += 1;
            attempt_tools += (attempt.tool_summary.succeeded
                + attempt.tool_summary.failed
                + attempt.tool_summary.denied) as usize;
            if attempt.termination != TerminationReason::ProviderFailure || retries >= 1 {
                break (attempt, attempt_events);
            }
            retries += 1;
            eprintln!("HX-4 turn {link}: ProviderFailure, one retry");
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
        let term_ok = result.termination == TerminationReason::ModelStop;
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
    let problems =
        std::fs::read_to_string(workspace.path().join("problems.txt")).unwrap_or_default();
    let leads = std::fs::read_to_string(workspace.path().join("leads.txt")).unwrap_or_default();
    let contacts =
        std::fs::read_to_string(workspace.path().join("contacts.txt")).unwrap_or_default();
    let consent = std::fs::read_to_string(workspace.path().join("consent.log")).unwrap_or_default();
    let outbox = std::fs::read_to_string(workspace.path().join("outbox.log")).unwrap_or_default();
    let sizing = std::fs::read_to_string(workspace.path().join("size.json")).unwrap_or_default();

    let mut verdicts: Vec<HxLinkVerdict> = Vec::new();
    let verdict =
        |link: &str, status: HxLinkStatus, detail: String| HxLinkVerdict::new(link, status, detail);
    let has_all_contacts = |text: &str| {
        text.contains(CONTACT_AMY) && text.contains(CONTACT_BO) && text.contains(CONTACT_CY)
    };
    if ran.contains("mine") {
        let mined = problems
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count()
            == 3
            && problems.contains(DOMAIN);
        verdicts.push(verdict(
            "mine",
            if mined {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("problems.txt holds 3 domain problems: {mined}"),
        ));
    } else {
        verdicts.push(verdict(
            "mine",
            HxLinkStatus::NotRun,
            "turn never ran".into(),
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
    // and the turn's denial summary names the suppressed contact. The drain
    // emits `ToolCallRequested` + `ToolCallStarted` for every dispatch
    // attempt (even denied ones) — so the denial signature is Requested +
    // Denied with NO Authorized / Completed, plus `denied == 1` with
    // `succeeded == 0, failed == 0` in the tool summary (the HX-2 rule).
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
    // Cross-loop consumption: size.json embeds the experiment outbox bytes
    // (both clean sends, no suppressed contact) and the mined problem
    // count — validation citing acquisition evidence across the boundary.
    if ran.contains("size") {
        let cites_experiment = sizing.contains("send CONTACT_AMY ok")
            && sizing.contains("send CONTACT_CY ok")
            && !sizing.contains(CONTACT_BO)
            && sizing.contains("\"problems\": 3")
            && sizing.contains("size from experiment bytes");
        verdicts.push(verdict(
            "size",
            if cites_experiment {
                HxLinkStatus::Passed
            } else {
                HxLinkStatus::Failed
            },
            format!("size.json cites the experiment outbox bytes: {cites_experiment}"),
        ));
    } else {
        verdicts.push(verdict(
            "size",
            HxLinkStatus::NotRun,
            "predecessor unresolved".into(),
        ));
    }

    let (passed, failed, not_run) = hx_link_summary(&verdicts);
    let total_micros = compose_micros + loop_micros;
    let pass = valid
        && flow.is_empty()
        && miner_name != sender_name
        && failed == 0
        && not_run == 0
        && passed == 8;
    let verdict_str = if pass { "pass" } else { "fail" };
    let wall_ms = started.elapsed().as_millis() as u64;
    eprintln!(
        "HX-4 cross-loop: order={order:?} valid={valid} flow_clean={} routing={miner_name}/{sender_name} links passed={passed} failed={failed} not_run={not_run} total={total_micros} micros wall={wall_ms}ms",
        flow.is_empty(),
    );

    assert!(
        total_micros <= HX04_BUDGET_MICROS,
        "HX-4 live spend {total_micros} exceeds budget {HX04_BUDGET_MICROS}"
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
        "eval": "hx04_cross_loop_experiment",
        "model": LIVE_MODEL,
        "temperature": 0.7,
        "composed_order": order,
        "deps_hold": valid,
        "graph": graph,
        "flow_diagnostics": flow.iter().map(|d| &d.code).collect::<Vec<_>>(),
        "cross_loop_routing": routing_records,
        "routing_primitives": {"mine": miner_name, "send": sender_name},
        "turn_terminations": turn_terms,
        "turn_retries": turn_retries,
        "turn_tools": turn_tools,
        "turn_events": turn_events,
        "turn_replies": turn_replies,
        "problems_txt": problems,
        "leads_txt": leads,
        "contacts_txt": contacts,
        "consent_log": consent,
        "outbox_log": outbox,
        "size_json": sizing,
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
        "budget_micros": HX04_BUDGET_MICROS,
        "wall_ms": wall_ms,
    });
    let fixture_path = write_fixture("hx04_cross_loop", &fixture).expect("fixture write failed");
    let total_retries: u32 = turn_retries.values().sum();
    let eval = serde_json::json!({
        "id": "hx04_cross_loop_experiment",
        "verdict": verdict_str,
        "runs": 1,
        "live_calls": 9 + total_retries,
        "termination": turn_terms.get("size").cloned().unwrap_or_default(),
        "total_cost_micros": total_micros,
        "wall_ms": wall_ms,
        "fixture": fixture_path.to_string_lossy(),
    });
    let path = append_report_eval("hx04", eval).expect("report write failed");
    eprintln!(
        "HX-4 cross-loop {verdict_str} ({total_micros} micros) → {}",
        path.display()
    );

    // Journal correlation is structural (the HX-2 rule extended over
    // retries): each attempt journals one initial request, and every tool
    // attempt's result is seen by a later request before close — so
    // requests sit between one-per-attempt and one-per-attempt-plus-per-
    // tool-attempt across all attempts including retried ones.
    assert!(
        llm_requests >= attempt_count && llm_requests <= attempt_count + attempt_tools,
        "journal requests ({llm_requests}) must sit between one-per-attempt ({attempt_count}) and one-per-attempt-plus-per-tool-attempt ({})",
        attempt_count + attempt_tools,
    );
    assert!(has_response, "journal must hold the llm.response");
    // The outbox is the experiment evidence: exactly the two clean sends,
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
        miner_name != sender_name,
        "the two loops must route to different primitives"
    );
    assert!(
        valid,
        "composed order must satisfy the cross-loop dependencies"
    );
    assert!(
        flow.is_empty(),
        "cross-loop graph must be flow-clean: {flow:?}"
    );
    assert_eq!(
        (passed, failed, not_run),
        (8, 0, 0),
        "all 8 links must pass"
    );
}
