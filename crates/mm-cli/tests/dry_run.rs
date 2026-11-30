//! Phase 7 parity tests: every subcommand builds the exact HTTP request
//! the server expects, without a server. Asserts method + path + body
//! (the `--dry-run` contract) and guards CLI/server schema drift against
//! the checked-in OpenAPI snapshot.

use clap::Parser;
use mm_cli::cli::Cli;
use mm_cli::client::build_request;
use serde_json::json;

fn spec(argv: &[&str]) -> mm_cli::client::RequestSpec {
    let mut full = vec!["mm"];
    full.extend(argv);
    let cli = Cli::try_parse_from(full).expect("cli parses");
    build_request(&cli.command).expect("request builds")
}

#[test]
fn plugin_verbs_map_to_management_routes() {
    assert_eq!(
        spec(&["plugin", "list"]),
        mm_cli::client::RequestSpec {
            method: "GET".into(),
            path: "/api/plugins".into(),
            body: None,
        }
    );
    let status = spec(&["plugin", "status", "memory"]);
    assert_eq!(status.method, "GET");
    assert_eq!(status.path, "/api/plugins/memory");
    assert_eq!(status.body, None);

    let enable = spec(&["plugin", "enable", "memory"]);
    assert_eq!(enable.method, "POST");
    assert_eq!(enable.path, "/api/plugins/memory/enable");
    assert_eq!(enable.body, None);

    let disable = spec(&["plugin", "disable", "memory"]);
    assert_eq!(disable.path, "/api/plugins/memory/disable");
    assert_eq!(disable.body, Some(json!({"confirm": false})));
    let disable = spec(&["plugin", "disable", "capabilities", "--confirm"]);
    assert_eq!(disable.body, Some(json!({"confirm": true})));

    let reload = spec(&["plugin", "reload", "memory", "--rebuild"]);
    assert_eq!(reload.path, "/api/plugins/memory/reload");
    assert_eq!(reload.body, Some(json!({"rebuild": true})));

    let uninstall = spec(&["plugin", "uninstall", "memory", "--confirm"]);
    assert_eq!(uninstall.method, "DELETE");
    assert_eq!(uninstall.path, "/api/plugins/memory");
    assert_eq!(uninstall.body, Some(json!({"confirm": true})));
}

#[test]
fn plugin_install_needs_exactly_one_source() {
    let install = spec(&["plugin", "install", "--path", "/tmp/pkg"]);
    assert_eq!(install.method, "POST");
    assert_eq!(install.path, "/api/plugins/install");
    assert_eq!(
        install.body,
        Some(json!({"path": "/tmp/pkg", "manifest": null, "enable": true}))
    );
    let install = spec(&[
        "plugin", "install", "--path", "/tmp/pkg", "--enable", "false",
    ]);
    assert_eq!(
        install.body,
        Some(json!({"path": "/tmp/pkg", "manifest": null, "enable": false}))
    );
    // --url stays offline in the spec (download happens at dispatch, not dry-run).
    let install = spec(&["plugin", "install", "--url", "https://example.com/pkg"]);
    assert_eq!(install.path, "/api/plugins/install");
    let body = install.body.expect("url install carries the url");
    assert_eq!(body["url"], "https://example.com/pkg");
    assert_eq!(body["enable"], true);

    let cli = Cli::try_parse_from(["mm", "plugin", "install"]).unwrap();
    assert!(build_request(&cli.command).is_err());
    let cli = Cli::try_parse_from([
        "mm",
        "plugin",
        "install",
        "--path",
        "/tmp/a",
        "--url",
        "https://example.com/b",
    ])
    .unwrap();
    assert!(build_request(&cli.command).is_err());
}

#[test]
fn graph_context_topic_system_server_map_to_live_routes() {
    let query = spec(&["graph", "query", "--graph", "urn:mm:graph:identity"]);
    assert_eq!(query.method, "POST");
    assert_eq!(query.path, "/api/graph/query");
    assert_eq!(
        query.body,
        Some(json!({"graph": "urn:mm:graph:identity", "limit": null}))
    );
    let query = spec(&[
        "graph",
        "query",
        "--graph",
        "urn:mm:graph:memory",
        "--limit",
        "7",
    ]);
    assert_eq!(
        query.body,
        Some(json!({"graph": "urn:mm:graph:memory", "limit": 7}))
    );

    let assemble = spec(&[
        "context",
        "assemble",
        "--area",
        "memory",
        "--operation",
        "recall",
        "--input",
        "hello",
    ]);
    assert_eq!(assemble.path, "/api/context/assemble");
    let body = assemble.body.unwrap();
    assert_eq!(body["area"], "memory");
    assert_eq!(body["operation"], "recall");
    assert_eq!(body["input"], "hello");

    let show = spec(&["topic", "show"]);
    assert_eq!(
        (show.method.as_str(), show.path.as_str()),
        ("GET", "/api/topic")
    );
    let cli = Cli::try_parse_from(["mm", "topic", "refresh"]).unwrap();
    assert!(build_request(&cli.command).is_err());

    let status = spec(&["system", "status"]);
    assert_eq!(
        (status.method.as_str(), status.path.as_str()),
        ("GET", "/api/system/status")
    );
    let caps = spec(&["system", "capabilities"]);
    assert_eq!(caps.path, "/api/system/capabilities");

    let health = spec(&["server", "health"]);
    assert_eq!(
        (health.method.as_str(), health.path.as_str()),
        ("GET", "/api/health")
    );
    let sessions = spec(&["server", "sessions"]);
    assert_eq!(sessions.path, "/api/sessions");
}

#[test]
fn cli_paths_match_the_openapi_snapshot() {
    let snapshot: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mm-serve/src/routes/plugins_openapi.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let paths = snapshot["paths"].as_object().unwrap();
    let cases: Vec<Vec<&str>> = vec![
        vec!["plugin", "list"],
        vec!["plugin", "status", "memory"],
        vec!["plugin", "enable", "memory"],
        vec!["plugin", "disable", "memory"],
        vec!["plugin", "reload", "memory"],
        vec!["plugin", "install", "--path", "/tmp/pkg"],
        vec!["plugin", "uninstall", "memory", "--confirm"],
        vec!["graph", "query", "--graph", "urn:mm:graph:identity"],
        vec![
            "context",
            "assemble",
            "--area",
            "memory",
            "--operation",
            "recall",
        ],
        vec!["topic", "show"],
        vec!["system", "status"],
        vec!["system", "capabilities"],
    ];
    for argv in cases {
        let request = spec(&argv);
        // Management + pass-through reads live behind the same gate docs;
        // /api/health and /api/sessions are intentional extras (CLI
        // convenience reads, covered by the server router, not the
        // management OpenAPI file).
        let normalized = request
            .path
            .split('/')
            .map(|segment| {
                if segment.is_empty()
                    || segment == "api"
                    || segment == "plugins"
                    || segment == "graph"
                    || segment == "context"
                    || segment == "topic"
                    || segment == "system"
                    || segment == "install"
                    || segment == "openapi.json"
                    || segment == "query"
                    || segment == "assemble"
                    || segment == "status"
                    || segment == "capabilities"
                    || segment == "enable"
                    || segment == "disable"
                    || segment == "reload"
                {
                    segment.to_owned()
                } else {
                    "{id}".to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        assert!(
            paths.contains_key(&normalized),
            "CLI path {} (from {:?}) missing from openapi.json",
            normalized,
            argv
        );
    }
}
