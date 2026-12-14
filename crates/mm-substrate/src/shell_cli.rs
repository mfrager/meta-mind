//! Shell CLIs behind `bash` (single-`bash` collapse, Phase 1 dual surface).
//!
//! The substrate tools stay in the model spec as aliases; this module maps
//! the documented shell spellings to the same `(tool, args)` pairs the
//! router dispatches, so `bash` with `being …` / `playbook …` / `harness …`
//! reaches the identical backends verbatim. No new backend, no routing
//! change: [`parse_command`] is pure, and dispatch stays
//! [`ToolRouter::execute`][crate::router::ToolRouter::execute].
//!
//! Grammar (quote-aware, single/double quotes + backslash escapes):
//!
//! - `being <op> '<json>'` where `<op>` is one of `context`, `invoke`,
//!   `graph`, `topic-refresh` (alias for `topic.refresh`), `agent`,
//!   `system`. The JSON object is the tool's arguments; absent means `{}`.
//! - `playbook consult '<request>' [--limit N]`
//! - `playbook inspect <name>`
//! - `playbook propose '<artifacts>' --confirm`
//! - `harness status` (local, no backend). `harness compact` / `harness
//!   meter` parse but return a typed Phase-3 error (context
//!   self-management is not built yet).
//!
//! Anything not starting with `being` / `playbook` / `harness` is not a CLI
//! command ([`parse_command`] returns `None`) and runs as an ordinary shell
//! command.

use crate::tools::{
    AGENT_TOOL, CONTEXT_TOOL, GRAPH_TOOL, INVOKE_TOOL, PLAYBOOK_TOOL, SYSTEM_TOOL,
    TOPIC_REFRESH_TOOL,
};

/// A parsed shell CLI invocation.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellCommand {
    /// Dispatch through the substrate router with this tool + args.
    Substrate {
        /// Substrate tool name (`context`, `invoke`, …, `playbook`).
        tool: String,
        /// Tool arguments.
        args: serde_json::Value,
    },
    /// Local read-only surface report (no backend, no journal).
    HarnessStatus,
}

/// Split a command line into argv, honoring single quotes, double quotes,
///
/// and backslash escapes. Returns `Err` on unterminated quoting.
fn split_argv(command: &str) -> Result<Vec<String>, String> {
    let mut argv = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut in_token = false;
    for ch in command.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            in_token = true;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
        } else if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            in_token = true;
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
            in_token = true;
        } else if ch.is_whitespace() {
            if in_token {
                argv.push(std::mem::take(&mut current));
                in_token = false;
            }
        } else {
            current.push(ch);
            in_token = true;
        }
    }
    if escaped {
        current.push('\\');
    }
    if quote.is_some() {
        return Err("unterminated quote in shell command".into());
    }
    if in_token {
        argv.push(current);
    }
    Ok(argv)
}

/// Usage text shared by every parse error (model-visible, adaptive).
fn usage() -> String {
    "usage: being <context|invoke|graph|topic-refresh|agent|system> '<json-args>'; \
     playbook consult '<request>' [--limit N] | playbook inspect <name> | \
     playbook propose '<artifacts>' --confirm; harness status"
        .into()
}

/// Parse one `bash` command line.
///
/// - `None`: not a CLI command — run it as an ordinary shell command.
/// - `Some(Ok(_))`: a CLI invocation.
/// - `Some(Err(_))`: CLI-shaped but malformed (model-visible usage error).
pub fn parse_command(command: &str) -> Option<Result<ShellCommand, String>> {
    let argv = match split_argv(command) {
        Ok(argv) => argv,
        Err(error) => return Some(Err(error)),
    };
    let head = argv.first().map(String::as_str)?;
    match head {
        "being" | "playbook" | "harness" => Some(parse_cli(&argv)),
        _ => None,
    }
}

fn parse_cli(argv: &[String]) -> Result<ShellCommand, String> {
    match argv[0].as_str() {
        "being" => parse_being(&argv[1..]),
        "playbook" => parse_playbook(&argv[1..]),
        "harness" => parse_harness(&argv[1..]),
        _ => Err(usage()),
    }
}

fn parse_json_args(raw: Option<&String>) -> Result<serde_json::Value, String> {
    match raw {
        None => Ok(serde_json::Value::Object(Default::default())),
        Some(text) => serde_json::from_str(text)
            .map_err(|error| format!("being args must be a JSON object: {error}")),
    }
}

fn parse_being(rest: &[String]) -> Result<ShellCommand, String> {
    let op = rest.first().map(String::as_str).ok_or_else(usage)?;
    let tool = match op {
        "context" => CONTEXT_TOOL,
        "invoke" => INVOKE_TOOL,
        "graph" => GRAPH_TOOL,
        "topic-refresh" => TOPIC_REFRESH_TOOL,
        "agent" => AGENT_TOOL,
        "system" => SYSTEM_TOOL,
        _ => return Err(format!("unknown being operation `{op}`. {}", usage())),
    };
    if rest.len() > 2 {
        return Err(usage());
    }
    let args = parse_json_args(rest.get(1))?;
    if !args.is_object() {
        return Err("being args must be a JSON object".into());
    }
    Ok(ShellCommand::Substrate {
        tool: tool.into(),
        args,
    })
}

fn parse_playbook(rest: &[String]) -> Result<ShellCommand, String> {
    let op = rest.first().map(String::as_str).ok_or_else(usage)?;
    match op {
        "consult" => {
            let mut request: Option<&str> = None;
            let mut limit: Option<u64> = None;
            let mut index = 1;
            while index < rest.len() {
                match rest[index].as_str() {
                    "--limit" => {
                        let raw = rest.get(index + 1).ok_or_else(usage)?;
                        limit = Some(
                            raw.parse::<u64>()
                                .map_err(|_| format!("--limit must be an integer. {}", usage()))?,
                        );
                        index += 2;
                    }
                    other if other.starts_with("--") => {
                        return Err(format!("unknown playbook flag `{other}`. {}", usage()));
                    }
                    text => {
                        if request.is_some() {
                            return Err(usage());
                        }
                        request = Some(text);
                        index += 1;
                    }
                }
            }
            let request = request.ok_or_else(usage)?;
            if request.trim().is_empty() {
                return Err("playbook consult needs a non-empty request".into());
            }
            let mut args = serde_json::json!({"operation": "consult", "request": request});
            if let Some(limit) = limit {
                args["limit"] = limit.into();
            }
            Ok(ShellCommand::Substrate {
                tool: PLAYBOOK_TOOL.into(),
                args,
            })
        }
        "inspect" => {
            if rest.len() != 2 {
                return Err(usage());
            }
            let name = rest[1].trim();
            if name.is_empty() {
                return Err("playbook inspect needs a name".into());
            }
            Ok(ShellCommand::Substrate {
                tool: PLAYBOOK_TOOL.into(),
                args: serde_json::json!({"operation": "inspect", "name": name}),
            })
        }
        "propose" => {
            let mut artifacts: Option<&str> = None;
            let mut confirm = false;
            let mut index = 1;
            while index < rest.len() {
                match rest[index].as_str() {
                    "--confirm" => {
                        confirm = true;
                        index += 1;
                    }
                    other if other.starts_with("--") => {
                        return Err(format!("unknown playbook flag `{other}`. {}", usage()));
                    }
                    text => {
                        if artifacts.is_some() {
                            return Err(usage());
                        }
                        artifacts = Some(text);
                        index += 1;
                    }
                }
            }
            let artifacts = artifacts.ok_or_else(usage)?;
            if artifacts.trim().is_empty() {
                return Err("playbook propose needs non-empty artifacts".into());
            }
            if !confirm {
                return Err(
                    "playbook propose publishes to the shared library and requires --confirm"
                        .into(),
                );
            }
            Ok(ShellCommand::Substrate {
                tool: PLAYBOOK_TOOL.into(),
                args: serde_json::json!({
                    "operation": "propose",
                    "artifacts": artifacts,
                    "confirm": true,
                }),
            })
        }
        _ => Err(format!("unknown playbook operation `{op}`. {}", usage())),
    }
}

fn parse_harness(rest: &[String]) -> Result<ShellCommand, String> {
    match rest.first().map(String::as_str) {
        Some("status") if rest.len() == 1 => Ok(ShellCommand::HarnessStatus),
        Some("compact") | Some("meter") => Err(
            "harness compact/meter arrives in Phase 3 (context self-management is not built yet)"
                .into(),
        ),
        _ => Err(usage()),
    }
}

/// Local `harness status` payload (no backend, no journal).
#[must_use]
pub fn harness_status() -> serde_json::Value {
    serde_json::json!({
        "surface": "bash",
        "clis": ["being", "playbook", "harness"],
        "phase": "single-bash dual surface (substrate tools remain as aliases)",
    })
}

/// Prompt fragment documenting the shell CLIs (~20 lines, plain prose —
/// never schema text, so the static-prefix gate stays green).
#[must_use]
pub fn shell_fragment() -> String {
    String::from(
        "The same Being controls are also shell commands through bash, so one tool reaches \\\n         everything. being <operation> with JSON args calls the matching control: context, \\\n         invoke, graph, topic-refresh, agent, system. playbook consult with a short description \\\n         returns the closest reusable procedures; playbook inspect with a name returns one entry \\\n         in full. playbook propose with a description of completed work needs --confirm and runs \\\n         the same independent validation, publishing only on a pass. harness status reports the \\\n         shell surface itself. Prefer the shell spellings when they fit; the named tools stay as \\\n         aliases during the transition.\n",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_cli_commands_fall_through_to_the_shell() {
        for command in ["ls -la", "echo hi", "being2 x", "PLAYBOOK consult q"] {
            assert_eq!(parse_command(command), None, "{command}");
        }
    }

    #[test]
    fn being_maps_each_operation_to_its_tool_with_json_args() {
        for (op, tool) in [
            ("context", "context"),
            ("invoke", "invoke"),
            ("graph", "graph"),
            ("topic-refresh", "topic.refresh"),
            ("agent", "agent"),
            ("system", "system"),
        ] {
            let parsed = parse_command(&format!(r#"being {op} '{{"a": 1}}'"#))
                .expect("cli")
                .expect("ok");
            assert_eq!(
                parsed,
                ShellCommand::Substrate {
                    tool: tool.into(),
                    args: serde_json::json!({"a": 1}),
                },
                "{op}"
            );
        }
        // Absent args mean `{}`.
        let parsed = parse_command("being system").expect("cli").expect("ok");
        assert_eq!(
            parsed,
            ShellCommand::Substrate {
                tool: "system".into(),
                args: serde_json::json!({}),
            }
        );
    }

    #[test]
    fn being_rejects_unknown_ops_bad_json_and_extra_positionals() {
        assert!(parse_command("being nope '{}'").expect("cli").is_err());
        assert!(parse_command("being invoke '{oops'").expect("cli").is_err());
        assert!(parse_command(r#"being invoke '[]'"#).expect("cli").is_err());
        assert!(parse_command(r#"being invoke '{}' extra"#)
            .expect("cli")
            .is_err());
        assert!(parse_command("being").expect("cli").is_err());
    }

    #[test]
    fn playbook_consult_inspect_and_propose_shapes() {
        let parsed = parse_command("playbook consult 'summarize the timeline'")
            .expect("cli")
            .expect("ok");
        assert_eq!(
            parsed,
            ShellCommand::Substrate {
                tool: "playbook".into(),
                args: serde_json::json!({"operation": "consult", "request": "summarize the timeline"}),
            }
        );
        let parsed = parse_command("playbook consult 'do it' --limit 3")
            .expect("cli")
            .expect("ok");
        assert_eq!(
            parsed,
            ShellCommand::Substrate {
                tool: "playbook".into(),
                args: serde_json::json!({"operation": "consult", "request": "do it", "limit": 3}),
            }
        );
        let parsed = parse_command("playbook inspect plan")
            .expect("cli")
            .expect("ok");
        assert_eq!(
            parsed,
            ShellCommand::Substrate {
                tool: "playbook".into(),
                args: serde_json::json!({"operation": "inspect", "name": "plan"}),
            }
        );
        // Propose without --confirm is a typed refusal, not a silent publish.
        assert!(parse_command("playbook propose 'did work'")
            .expect("cli")
            .is_err());
        let parsed = parse_command("playbook propose 'did work' --confirm")
            .expect("cli")
            .expect("ok");
        assert_eq!(
            parsed,
            ShellCommand::Substrate {
                tool: "playbook".into(),
                args: serde_json::json!({"operation": "propose", "artifacts": "did work", "confirm": true}),
            }
        );
        assert!(parse_command("playbook delete").expect("cli").is_err());
    }

    #[test]
    fn harness_status_is_local_while_compact_and_meter_wait_for_phase_3() {
        assert_eq!(
            parse_command("harness status").expect("cli").expect("ok"),
            ShellCommand::HarnessStatus
        );
        let compact = parse_command("harness compact").expect("cli");
        assert!(compact.is_err());
        assert!(compact.unwrap_err().contains("Phase 3"));
    }

    #[test]
    fn quoting_handles_json_with_spaces() {
        let parsed = parse_command(
            r#"being invoke '{"capability": "memory.store", "input": {"text": "hi there"}}'"#,
        )
        .expect("cli")
        .expect("ok");
        match parsed {
            ShellCommand::Substrate { tool, args } => {
                assert_eq!(tool, "invoke");
                assert_eq!(args["capability"], "memory.store");
                assert_eq!(args["input"]["text"], "hi there");
            }
            ShellCommand::HarnessStatus => panic!("wrong variant"),
        }
    }

    #[test]
    fn cli_dispatch_matches_direct_dispatch_payload_for_payload() {
        use std::sync::Arc;

        use crate::router::{CallCtx, MockBackend, ToolRouter};
        let backend: Arc<dyn crate::router::ModuleBackend> =
            Arc::new(MockBackend::new().on("memory.store", "memory", |input| {
                Ok(serde_json::json!({"stored": true, "input": input}))
            }));
        let (router, _) = ToolRouter::for_test(backend, vec![]);
        let ctx = CallCtx::test("s", "c1");
        let cases = [
            (
                r#"being invoke '{"capability": "memory.store", "input": {"text": "hi"}}'"#,
                "invoke",
                serde_json::json!({"capability": "memory.store", "input": {"text": "hi"}}),
            ),
            (
                "being topic-refresh",
                "topic.refresh",
                serde_json::json!({}),
            ),
        ];
        for (command, tool, args) in cases {
            let parsed = parse_command(command).expect("cli").expect("ok");
            let ShellCommand::Substrate {
                tool: parsed_tool,
                args: parsed_args,
            } = parsed
            else {
                panic!("expected substrate for {command}");
            };
            assert_eq!(parsed_tool, tool);
            assert_eq!(parsed_args, args);
            // Dispatching the parsed pair must equal dispatching the direct
            // pair: the CLI reuses the backend verbatim (no second path).
            let via_cli = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(router.execute(&parsed_tool, &parsed_args, &ctx));
            let direct = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(router.execute(tool, &args, &ctx));
            assert_eq!(via_cli.ok, direct.ok, "{command}");
            assert_eq!(via_cli.payload, direct.payload, "{command}");
        }
    }

    #[test]
    fn fragment_stays_small_prose_only_and_names_no_entries() {
        let fragment = shell_fragment();
        assert!(
            fragment.lines().count() <= 30,
            "keep the static prefix small"
        );
        assert!(fragment.contains("being"));
        assert!(fragment.contains("playbook"));
        assert!(fragment.contains("harness status"));
        // Static-prefix gate words must never appear in prompt prose.
        for banned in [
            "\"parameters\"",
            "ToolSchema",
            "additionalProperties",
            "$schema",
            "descriptorHash",
            "InterfaceDescriptor",
        ] {
            assert!(
                !fragment.contains(banned),
                "{banned} leaked into the prompt"
            );
        }
    }
}
