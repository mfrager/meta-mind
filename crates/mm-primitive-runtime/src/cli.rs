//! `graph` CLI (§2.5): `init | add-node | add-edge | set-request | run |
//! status | explain | abandon | compose | demand`.
//!
//! House style: pure `graph_cli` over the store returning bounded text,
//! machine JSON, and a §2.5 exit code (0 ok, 2 usage, 5 invalid graph,
//! 6 budget refused). `run` validates and prints the execution plan;
//! node execution is driven by the library scheduler with a bound frame
//! executor (P6+), never by the CLI.

use mm_primitive_core::{ChannelSet, NodeId, TaskId};

use crate::compose::ComposeHelper;
use crate::graph::GraphStore;

/// Bounded CLI output (text + JSON).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    /// Exit code (§2.5).
    pub exit_code: i32,
    /// Human-bounded text.
    pub text: String,
    /// Machine payload.
    pub payload: serde_json::Value,
}

/// `graph ...` over a store and composer.
#[must_use]
pub fn graph_cli(store: &GraphStore, helper: &ComposeHelper, argv: &[&str]) -> CliOutput {
    match argv {
        ["init", rest @ ..] => {
            let task = flag(rest, "--task").and_then(|text| text.parse().ok()).unwrap_or_else(TaskId::new);
            let graph = store.create(task);
            CliOutput {
                exit_code: 0,
                text: format!("graph {graph}\n"),
                payload: serde_json::json!({"graph": graph, "task": task.as_string()}),
            }
        }
        ["add-node", rest @ ..] => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            let Some(primitive) = flag(rest, "--primitive") else {
                return usage("missing --primitive <id>".into());
            };
            let Some(request) = flag(rest, "--request") else {
                return usage("missing --request <text>".into());
            };
            let primitive = match primitive.parse() {
                Ok(id) => id,
                Err(_) => return usage(format!("bad primitive id `{primitive}`")),
            };
            let need = flag(rest, "--need").unwrap_or_default();
            let rationale = flag(rest, "--rationale").unwrap_or_default();
            match store.add_node(&graph, primitive, request, need, 0, rationale) {
                Ok(node) => CliOutput {
                    exit_code: 0,
                    text: format!("node {}\n", node.0),
                    payload: serde_json::json!({"graph": graph, "node": node.0.to_string()}),
                },
                Err(error) => invalid(graph, error.to_string()),
            }
        }
        ["add-edge", rest @ ..] => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            let (Some(from), Some(to)) = (flag(rest, "--from"), flag(rest, "--to")) else {
                return usage("missing --from/--to <node>".into());
            };
            let channels = parse_channels(&flag(rest, "--channels").unwrap_or_else(|| "result".into()));
            let (Some(from), Some(to)) = (parse_node(&from), parse_node(&to)) else {
                return usage("bad node id".into());
            };
            match store.add_edge(&graph, from, to, channels) {
                Ok(()) => CliOutput {
                    exit_code: 0,
                    text: format!("edge {} -> {}\n", from.0, to.0),
                    payload: serde_json::json!({"graph": graph}),
                },
                Err(error) => invalid(graph, error.to_string()),
            }
        }
        ["set-request", rest @ ..] => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            let (Some(node), Some(request)) = (flag(rest, "--node"), flag(rest, "--request")) else {
                return usage("missing --node/--request".into());
            };
            let Some(node) = parse_node(&node) else {
                return usage("bad node id".into());
            };
            match store.set_request(&graph, node, request) {
                Ok(()) => CliOutput {
                    exit_code: 0,
                    text: format!("node {} request updated\n", node.0),
                    payload: serde_json::json!({"graph": graph}),
                },
                Err(error) => invalid(graph, error.to_string()),
            }
        }
        ["run", rest @ ..] => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            match store.validate(&graph, false) {
                Ok(report) => CliOutput {
                    exit_code: 0,
                    text: format!(
                        "plan: {} round(s), {} node(s)\n{}",
                        report.plan.len(),
                        report.nodes,
                        report
                            .plan
                            .iter()
                            .enumerate()
                            .map(|(round, nodes)| format!("round {round}: {}\n", nodes.join(", ")))
                            .collect::<String>()
                    ),
                    payload: serde_json::json!({"graph": graph, "plan": report.plan}),
                },
                Err(error) => invalid(graph, error.to_string()),
            }
        }
        ["status", rest @ ..] => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            match store.get(&graph) {
                None => invalid(graph, "unknown graph".into()),
                Some((snapshot, revision)) => {
                    let mut text = format!(
                        "graph {graph} revision {revision} round {}\n",
                        snapshot.revision_round
                    );
                    let mut nodes: Vec<_> = snapshot.nodes.values().collect();
                    nodes.sort_by_key(|activation| activation.node);
                    for activation in nodes.iter().take(20) {
                        text.push_str(&format!(
                            "- {} {:?} {}\n",
                            activation.node.0,
                            activation.state,
                            activation.request.chars().take(80).collect::<String>(),
                        ));
                    }
                    CliOutput {
                        exit_code: 0,
                        text,
                        payload: serde_json::json!({
                            "graph": graph,
                            "revision": revision,
                            "states": nodes.iter().map(|activation| format!("{:?}", activation.state)).collect::<Vec<_>>(),
                        }),
                    }
                }
            }
        }
        ["explain", rest @ ..] => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            match store.get(&graph) {
                None => invalid(graph, "unknown graph".into()),
                Some((snapshot, _)) => {
                    if let Some(node) = flag(rest, "--node") {
                        let Some(node) = parse_node(&node) else {
                            return usage("bad node id".into());
                        };
                        return match snapshot.nodes.get(&node) {
                            None => invalid(graph, format!("unknown node {node}", node = node.0)),
                            Some(activation) => CliOutput {
                                exit_code: 0,
                                text: format!(
                                    "node {}\nrequest: {}\nneed: {} (routing {})\nrationale: {}\nstate: {:?} attempt {}\n",
                                    activation.node.0,
                                    activation.request,
                                    activation.need_id,
                                    activation.routing_index,
                                    activation.rationale,
                                    activation.state,
                                    activation.attempt,
                                ),
                                payload: serde_json::to_value(activation).unwrap_or_default(),
                            },
                        };
                    }
                    let mut text = format!("graph {graph}: {} node(s)\n", snapshot.nodes.len());
                    for activation in snapshot.nodes.values() {
                        text.push_str(&format!(
                            "- {} <- {}: {}\n",
                            activation.node.0,
                            activation.need_id,
                            activation.rationale.chars().take(100).collect::<String>(),
                        ));
                    }
                    CliOutput {
                        exit_code: 0,
                        text,
                        payload: serde_json::json!({"graph": graph}),
                    }
                }
            }
        }
        ["abandon", rest @ ..] => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            match store.abandon(&graph) {
                Ok(()) => CliOutput {
                    exit_code: 0,
                    text: format!("abandoned {graph} (artifacts preserved)\n"),
                    payload: serde_json::json!({"graph": graph, "abandoned": true}),
                },
                Err(error) => invalid(graph, error.to_string()),
            }
        }
        ["compose", rest @ ..] if rest.contains(&"--dry-run") => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            let Some(need) = flag(rest, "--need") else {
                return usage("missing --need <text>".into());
            };
            let query = flag(rest, "--query").unwrap_or_else(|| need.clone());
            let top: usize = flag(rest, "--top").and_then(|text| text.parse().ok()).unwrap_or(5);
            let rationale = flag(rest, "--rationale").unwrap_or_default();
            match helper.compose_step(store, &graph, &need, top.min(20), &rationale, true) {
                Ok(proposal) => {
                    let routed = proposal.routed.iter().map(|need| {
                        serde_json::json!({
                            "need": need.need_id,
                            "chosen": need.chosen.map(|id| id.as_string()),
                            "request": need.localized_request,
                            "uncovered": need.chosen.is_none(),
                        })
                    }).collect::<Vec<_>>();
                    CliOutput {
                        exit_code: 0,
                        text: format!(
                            "dry-run: {} routed, {} uncovered, |A|={} K={} D={}\n",
                            proposal.routed.len(),
                            proposal.uncovered.len(),
                            proposal.demand.activations,
                            proposal.demand.routings,
                            proposal.demand.needs,
                        ),
                        payload: serde_json::json!({
                            "graph": graph,
                            "routed": routed,
                            "uncovered": proposal.uncovered,
                            "demand": proposal.demand,
                            "query": query,
                        }),
                    }
                }
                Err(error) => CliOutput {
                    exit_code: 6,
                    text: format!("{error}\n"),
                    payload: serde_json::json!({}),
                },
            }
        }
        ["demand", rest @ ..] => {
            let Some(graph) = flag(rest, "--graph") else {
                return usage("missing --graph <id>".into());
            };
            match store.get(&graph) {
                None => invalid(graph, "unknown graph".into()),
                Some((snapshot, _)) => {
                    let demand = helper.demand_of(&snapshot);
                    let ok = crate::demand::check_demand(&demand).is_ok();
                    CliOutput {
                        exit_code: 0,
                        text: format!(
                            "|A|={} K={} D={} rho={} ({})\n",
                            demand.activations,
                            demand.routings,
                            demand.needs,
                            demand.rho,
                            if ok { "bound holds" } else { "BOUND VIOLATED" },
                        ),
                        payload: serde_json::json!({"graph": graph, "demand": demand, "holds": ok}),
                    }
                }
            }
        }
        _ => usage(
            "usage: graph init [--task <id>] | add-node | add-edge | set-request | run | status | explain | abandon | compose --dry-run | demand".into(),
        ),
    }
}

fn parse_node(text: &str) -> Option<NodeId> {
    ulid::Ulid::from_string(text).ok().map(NodeId)
}

fn flag(argv: &[impl AsRef<str>], name: &str) -> Option<String> {
    argv.windows(2)
        .find(|pair| pair[0].as_ref() == name)
        .map(|pair| pair[1].as_ref().to_string())
}

fn parse_channels(text: &str) -> ChannelSet {
    let mut channels = ChannelSet::default();
    for part in text.split(',') {
        match part.trim() {
            "result" => channels.result = true,
            "requirement" => channels.requirement = true,
            "context" => channels.context = true,
            "warning" => channels.warning = true,
            _ => {}
        }
    }
    if !channels.result && !channels.requirement && !channels.context && !channels.warning {
        channels.result = true;
    }
    channels
}

fn invalid(graph: String, message: String) -> CliOutput {
    CliOutput {
        exit_code: 5,
        text: format!("{message}\n"),
        payload: serde_json::json!({"graph": graph}),
    }
}

fn usage(message: String) -> CliOutput {
    CliOutput {
        exit_code: 2,
        text: format!(
            "{message}\nusage: graph init [--task <id>] | add-node | add-edge | set-request | run | status | explain | abandon | compose --dry-run | demand"
        ),
        payload: serde_json::json!({}),
    }
}
