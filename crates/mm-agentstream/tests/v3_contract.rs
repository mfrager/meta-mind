//! Phase 1 v3 contract fixtures: the frozen shape Phase 2 implements against.
//!
//! The fixtures are intentionally v3 while the Rust `SCHEMA_VERSION` stays at 2
//! and the generated wire file stays at v2. This test pins the future contract
//! without changing runtime behaviour.

use std::collections::HashSet;
use std::path::PathBuf;

use serde_json::Value;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v3")
}

fn read_lines(name: &str) -> Vec<String> {
    let text = std::fs::read_to_string(fixture_dir().join(name))
        .unwrap_or_else(|e| panic!("read {name}: {e}"));
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

const ENVELOPE_FIELDS: &[&str] = &[
    "v",
    "seq",
    "id",
    "sessionId",
    "at",
    "type",
    "source",
    "actor",
    "data",
];

const V3_TYPES: &[&str] = &[
    "session.started",
    "session.ended",
    "user.message",
    "agent.message",
    "mm.turn.submitted",
    "mm.turn.finished",
    "mm.turn.failed",
    "mm.prompt.rendered",
    "llm.request",
    "llm.delta",
    "llm.response",
    "llm.error",
    "llm.tool.call",
    "mm.tool.result",
    "mm.context.loaded",
    "mm.context.written",
    "mm.app.started",
    "mm.view.changed",
    "mm.error",
];

#[test]
fn v3_one_turn_has_the_full_envelope_and_monotonic_seq() {
    let lines = read_lines("one_turn.jsonl");
    assert!(
        lines.len() >= 10,
        "one turn should bracket LLM rows with MM rows"
    );

    let mut last_seq = 0u64;
    let mut seen: HashSet<String> = HashSet::new();
    for (index, line) in lines.iter().enumerate() {
        let value: Value =
            serde_json::from_str(line).unwrap_or_else(|e| panic!("line {index} is JSON: {e}"));
        for field in ENVELOPE_FIELDS {
            assert!(
                value.get(*field).is_some(),
                "line {index} is missing envelope field `{field}`"
            );
        }
        assert_eq!(value["v"], 3, "line {index} must be v3");
        let seq = value["seq"].as_u64().expect("seq is a number");
        assert_eq!(seq, last_seq + 1, "seq must be monotonic without gaps");
        last_seq = seq;
        let event_type = value["type"].as_str().expect("type is a string");
        assert!(
            V3_TYPES.contains(&event_type),
            "line {index} has an unlisted v3 type `{event_type}`"
        );
        seen.insert(event_type.to_owned());
        let actor = value["actor"].as_str().expect("actor is a string");
        assert!(
            matches!(actor, "mm" | "llm" | "user"),
            "line {index} has actor `{actor}`"
        );
        assert!(value["id"].as_str().is_some_and(|id| id.len() == 26));
    }

    // MM rows on both sides of the LLM rows, in order.
    let types: Vec<String> = lines
        .iter()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let first_llm = types
        .iter()
        .position(|t| t == "llm.request")
        .expect("llm.request");
    let last_llm = types
        .iter()
        .rposition(|t| t == "llm.response")
        .expect("llm.response");
    assert!(types[..first_llm].contains(&"mm.turn.submitted".to_owned()));
    assert!(types[last_llm..].contains(&"mm.turn.finished".to_owned()));
    assert!(seen.contains("mm.context.loaded"));
    assert!(seen.contains("mm.context.written"));

    // No live-only deltas are persisted in the file.
    assert!(
        !seen.contains("llm.delta"),
        "llm.delta is live-only and must not appear in the JSONL"
    );
}

#[test]
fn v3_llm_request_carries_complete_messages_and_two_tools() {
    let lines = read_lines("one_turn.jsonl");
    let request = lines
        .iter()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|v| v["type"] == "llm.request")
        .expect("one_turn has llm.request");
    let messages = request["data"]["messages"]
        .as_array()
        .expect("llm.request.data.messages is an array");
    assert!(!messages.is_empty(), "prompt messages must be non-empty");
    for (i, m) in messages.iter().enumerate() {
        assert!(
            m.get("role").and_then(Value::as_str).is_some(),
            "message {i} has a role"
        );
        assert!(
            m.get("content").and_then(Value::as_str).is_some(),
            "message {i} has content"
        );
    }
    let tools = request["data"]["tools"]
        .as_array()
        .expect("llm.request.data.tools is an array");
    let names: HashSet<&str> = tools
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(names, HashSet::from(["data.read", "data.write"]));

    // The fixture messages file is exactly what the request logged.
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(fixture_dir().join("one_turn.messages.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        Value::Array(messages.clone()),
        expected,
        "one_turn.messages.json must equal llm.request.data.messages"
    );
}

#[test]
fn v3_unknown_context_is_all_unknown_except_identity() {
    let xml = std::fs::read_to_string(fixture_dir().join("unknown_context.rdf.xml")).unwrap();
    for probe in [
        "urn:mm:self",
        "urn:mm:user",
        "urn:mm:session",
        "urn:mm:conversation",
        "urn:mm:unknown",
        "<mm:name>Metamind</mm:name>",
    ] {
        assert!(xml.contains(probe), "unknown context must contain {probe}");
    }
    // Three unknown-valued fields: self.state, user.name, session.name, conversation.topic
    // (session.id is the concrete session ULID).
    let unknown_refs = xml.matches("urn:mm:unknown").count();
    assert!(
        unknown_refs >= 5,
        "unknown context should reference urn:mm:unknown repeatedly, saw {unknown_refs}"
    );
}

#[test]
fn v3_schema_lists_exactly_the_phase1_envelope() {
    let schema: Value =
        serde_json::from_str(&std::fs::read_to_string(fixture_dir().join("schema.json")).unwrap())
            .unwrap();
    let required: HashSet<&str> = schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for field in ENVELOPE_FIELDS {
        assert!(required.contains(field), "schema must require `{field}`");
    }
    let enum_types: HashSet<&str> = schema["properties"]["type"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let expected: HashSet<&str> = V3_TYPES.iter().copied().collect();
    assert_eq!(enum_types, expected);
}
