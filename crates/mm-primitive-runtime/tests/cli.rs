//! Graph CLI tests: init → add-node → add-edge → run/status/explain →
//! abandon, compose dry-run, demand. Mirrors the §2.5 surface.

mod common;

use mm_primitive_core::TaskId;

use common::fixture_stack;

fn sh(
    store: &mm_primitive_runtime::GraphStore,
    helper: &mm_primitive_runtime::ComposeHelper,
    argv: &[&str],
) -> mm_primitive_runtime::CliOutput {
    mm_primitive_runtime::graph_cli(store, helper, argv)
}

#[test]
fn cli_full_lifecycle() {
    let (store, helper, descriptors) = fixture_stack();
    let echo = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .expect("echo")
        .id;
    let echo = echo.as_string();
    let init = sh(&store, &helper, &["init"]);
    assert_eq!(init.exit_code, 0, "{}", init.text);
    let graph = init.payload["graph"].as_str().expect("graph").to_string();

    let node = |request: &str, need: &str| {
        let out = sh(
            &store,
            &helper,
            &[
                "add-node",
                "--graph",
                &graph,
                "--primitive",
                &echo,
                "--request",
                request,
                "--need",
                need,
                "--rationale",
                "covers it",
            ],
        );
        assert_eq!(out.exit_code, 0, "{}", out.text);
        out.payload["node"].as_str().expect("node").to_string()
    };
    let root = node("fetch the invoice", "need:fetch");
    let step = node("format the invoice", "need:format");
    assert_ne!(root, step);

    let edge = sh(
        &store,
        &helper,
        &[
            "add-edge",
            "--graph",
            &graph,
            "--from",
            &root,
            "--to",
            &step,
            "--channels",
            "result",
        ],
    );
    assert_eq!(edge.exit_code, 0, "{}", edge.text);

    let run = sh(&store, &helper, &["run", "--graph", &graph]);
    assert_eq!(run.exit_code, 0, "{}", run.text);
    assert_eq!(run.payload["plan"].as_array().map(Vec::len), Some(2));

    let status = sh(&store, &helper, &["status", "--graph", &graph]);
    assert_eq!(status.exit_code, 0);
    assert!(status.text.contains("Proposed"), "{}", status.text);

    let explain = sh(
        &store,
        &helper,
        &["explain", "--graph", &graph, "--node", &root],
    );
    assert_eq!(explain.exit_code, 0, "{}", explain.text);
    assert!(explain.text.contains("need:fetch"), "{}", explain.text);

    let demand = sh(&store, &helper, &["demand", "--graph", &graph]);
    assert_eq!(demand.exit_code, 0);
    assert!(demand.payload["holds"].as_bool().unwrap_or(false));

    let abandon = sh(&store, &helper, &["abandon", "--graph", &graph]);
    assert_eq!(abandon.exit_code, 0, "{}", abandon.text);
    let status = sh(&store, &helper, &["status", "--graph", &graph]);
    assert!(status.text.contains("Abandoned"), "{}", status.text);
}

#[test]
fn cli_compose_dry_run_and_demand() {
    let (store, helper, _) = fixture_stack();
    let init = sh(
        &store,
        &helper,
        &["init", "--task", &TaskId::new().as_string()],
    );
    let graph = init.payload["graph"].as_str().expect("graph").to_string();
    let dry = sh(
        &store,
        &helper,
        &[
            "compose",
            "--dry-run",
            "--graph",
            &graph,
            "--need",
            "echoes the input string",
            "--rationale",
            "echo covers it",
        ],
    );
    assert_eq!(dry.exit_code, 0, "{}", dry.text);
    assert_eq!(dry.payload["demand"]["activations"], 1);
    // Nothing stored by a dry run.
    let status = sh(&store, &helper, &["status", "--graph", &graph]);
    assert_eq!(status.exit_code, 0);
    assert_eq!(
        status.payload["states"].as_array().map(Vec::len),
        Some(0),
        "{}",
        status.text
    );
}

#[test]
fn cli_usage_and_invalid_graph() {
    let (store, helper, _) = fixture_stack();
    assert_eq!(sh(&store, &helper, &[]).exit_code, 2);
    assert_eq!(sh(&store, &helper, &["frobnicate"]).exit_code, 2);
    let missing = sh(&store, &helper, &["status", "--graph", "nope"]);
    assert_eq!(missing.exit_code, 5);
    let bad_node = sh(
        &store,
        &helper,
        &[
            "add-node",
            "--graph",
            "nope",
            "--primitive",
            "x",
            "--request",
            "y",
        ],
    );
    assert_eq!(bad_node.exit_code, 2, "bad primitive id is usage");
    let no_graph = sh(&store, &helper, &["run"]);
    assert_eq!(no_graph.exit_code, 2);
}

#[test]
fn cli_run_rejects_invalid_graph() {
    let (store, helper, descriptors) = fixture_stack();
    let echo = descriptors
        .iter()
        .find(|descriptor| descriptor.name == "echo")
        .expect("echo")
        .id
        .as_string();
    let init = sh(&store, &helper, &["init"]);
    let graph = init.payload["graph"].as_str().expect("graph").to_string();
    let a = sh(
        &store,
        &helper,
        &[
            "add-node",
            "--graph",
            &graph,
            "--primitive",
            &echo,
            "--request",
            "a",
            "--need",
            "n",
        ],
    );
    let b = sh(
        &store,
        &helper,
        &[
            "add-node",
            "--graph",
            &graph,
            "--primitive",
            &echo,
            "--request",
            "b",
            "--need",
            "m",
        ],
    );
    let a = a.payload["node"].as_str().expect("a").to_string();
    let b = b.payload["node"].as_str().expect("b").to_string();
    sh(
        &store,
        &helper,
        &[
            "add-edge",
            "--graph",
            &graph,
            "--from",
            &a,
            "--to",
            &b,
            "--channels",
            "result",
        ],
    );
    sh(
        &store,
        &helper,
        &[
            "add-edge",
            "--graph",
            &graph,
            "--from",
            &b,
            "--to",
            &a,
            "--channels",
            "result",
        ],
    );
    let run = sh(&store, &helper, &["run", "--graph", &graph]);
    assert_eq!(run.exit_code, 5, "cycle fails the run");
    assert!(run.text.contains("cycle"), "{}", run.text);
}
