//! Phase 2 `data` tool schema, responses, validation, and compact events.

mod common;

use std::sync::Arc;

use common::{open_raw, value, PROMPT};
use serde_json::{json, Value};
use talk_pack::data::DataService;
use talk_pack::runtime::{DataStore, ToolResult, ToolsExecute};
use talk_pack::{data_tool_schema, tool_command_summary, DataTools};

fn data_tools() -> (Arc<DataService>, DataTools) {
    let (_rdf, service) = open_raw(Some(PROMPT));
    let service = Arc::new(service);
    let tools = DataTools::new(service.clone());
    (service, tools)
}

fn call(tools: &DataTools, arguments: &str) -> ToolResult {
    tools.execute("data", arguments, None)
}

fn parse_payload(result: &ToolResult) -> Value {
    let text = if result.ok {
        &result.stdout
    } else {
        &result.error
    };
    serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("payload is not JSON ({error}): {text:?}"))
}

#[test]
fn data_tool_response_shape() {
    let (service, tools) = data_tools();
    let arguments = json!({
        "items": [
            {"op": "set", "path": "conversation.topic", "value": "RDF Runtime"},
            {"op": "set", "path": "projects.language", "value": "Rust"}
        ]
    })
    .to_string();
    let result = call(&tools, &arguments);
    assert!(result.ok, "{}", result.error);
    let payload = parse_payload(&result);
    assert_eq!(payload["ok"], true);
    assert!(payload["revision"].as_u64().unwrap() > 0);
    assert_eq!(
        payload["results"],
        json!([
            {"op": "set", "path": "conversation.topic", "ok": true},
            {"op": "set", "path": "projects.language", "ok": true}
        ])
    );
    assert_eq!(value(&service, "conversation.topic").as_deref(), Some("RDF Runtime"));

    let before = service.snapshot().unwrap();
    let failed = call(
        &tools,
        &json!({
            "items": [
                {"op": "set", "path": "projects.language", "value": "RDF"},
                {"op": "delete", "path": "projects.missing"}
            ]
        })
        .to_string(),
    );
    assert!(!failed.ok);
    let payload = parse_payload(&failed);
    assert_eq!(payload["ok"], false);
    assert!(payload["error"].as_str().unwrap().contains("does not exist"));
    assert_eq!(payload["failed_index"], 1);
    assert_eq!(payload["path"], "projects.missing");
    let after = service.snapshot().unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(value(&service, "projects.language").as_deref(), Some("Rust"));
}

#[test]
fn data_tool_rejects_unknown_fields() {
    let (service, tools) = data_tools();
    let before = service.snapshot().unwrap();
    let cases = [
        json!({"items": [], "extra": true}),
        json!({"items": [{"op": "set", "path": "projects.language", "value": "Rust", "extra": true}]}),
        json!({}),
        json!({"items": "not-an-array"}),
        json!({"items": [{"op": "set", "path": "projects.language"}]}),
        json!({"items": [{"op": "set", "path": "projects.language", "value": 3}]}),
        json!({"items": [{"op": "update", "path": "projects.language", "value": "Rust"}]}),
        json!({"items": [{"op": "delete", "path": "projects.language", "value": 3}]}),
        json!({"items": [{"op": "delete"}]}),
    ];
    for arguments in cases {
        let result = call(&tools, &arguments.to_string());
        assert!(!result.ok, "{arguments}");
        let payload = parse_payload(&result);
        assert_eq!(payload["ok"], false, "{arguments}");
        assert!(payload["error"].as_str().is_some(), "{arguments}");
    }
    let after = service.snapshot().unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(value(&service, "projects.language"), None);
}

#[test]
fn data_tool_schema_shape() {
    let schema = data_tool_schema();
    assert_eq!(schema.name, "data");
    assert_eq!(
        schema.parameters["required"],
        json!(["items"])
    );
    assert_eq!(schema.parameters["additionalProperties"], false);
    let item = &schema.parameters["properties"]["items"]["items"];
    assert_eq!(item["required"], json!(["op", "path"]));
    assert_eq!(item["additionalProperties"], false);
    assert_eq!(item["properties"]["op"]["enum"], json!(["set", "delete"]));
    assert_eq!(item["properties"]["path"]["type"], "string");
    assert_eq!(item["properties"]["value"]["type"], "string");
    assert!(schema.description.contains("dots, not slashes"));
    for root in ["user", "conversation", "projects", "requests"] {
        assert!(schema.description.contains(root), "description missing {root}");
    }
}

#[test]
fn data_tool_compact_event_fields() {
    let arguments = json!({
        "items": [
            {"op": "set", "path": "user.name", "value": "secret value"},
            {"op": "delete", "path": "projects.old"}
        ]
    })
    .to_string();
    let summary = tool_command_summary("data", &arguments);
    assert_eq!(summary, "data: 2 items");
    assert!(!summary.contains("secret value"));
    assert_eq!(summary.len() <= 64, true);
    assert_eq!(
        tool_command_summary("bash", r#"{"command":"ls /user"}"#),
        "ls /user"
    );
}

#[test]
fn data_tool_rejects_invalid_name_and_protected_path() {
    let (service, tools) = data_tools();
    let invalid = call(
        &tools,
        &json!({"items": [{"op": "set", "path": "user.name", "value": "   "}]}).to_string(),
    );
    assert!(!invalid.ok);
    let payload = parse_payload(&invalid);
    assert_eq!(payload["failed_index"], 0);
    assert_eq!(payload["path"], "user.name");
    assert!(payload["error"].as_str().unwrap().contains("must not be empty"));

    let protected = call(
        &tools,
        &json!({"items": [{"op": "set", "path": "runtime.policy", "value": "x"}]}).to_string(),
    );
    assert!(!protected.ok);
    let payload = parse_payload(&protected);
    assert_eq!(payload["failed_index"], 0);
    assert!(payload["error"].as_str().unwrap().contains("Protected path"));
    assert_eq!(value(&service, "user.name"), None);
}
