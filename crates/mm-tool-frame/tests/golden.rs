//! P3 exit artifact: golden resolver prompts/outputs.

mod common;

use mm_tool_frame::{resolver::ResolverPrompt, PlanStep, ToolRequestOrchestrator};

#[test]
fn golden_resolver_prompt() {
    let schemas = common::schema_table();
    let (schema, _, _) = &schemas["mail.send"];
    let step = PlanStep {
        index: 3,
        tool: "mail.send".into(),
        request: "Email the March invoice to the accountant.".into(),
        predecessors: vec![
            (0, "mail.search found m1".into()),
            (2, "drive.upload stored f9".into()),
        ],
    };
    let prompt =
        ToolRequestOrchestrator::resolver_prompt_for(schema, &step, &["no external cc".into()]);
    let rendered = prompt.render();
    // Golden prompt shape: frozen contract between frame and resident.
    for fragment in [
        "Resolve arguments for tool `mail.send`.",
        "- to: String, required=true, Recipient email address.",
        "- attachment: String, required=false, Attachment file id.",
        "Email the March invoice to the accountant.",
        "- step 0: mail.search found m1",
        "- step 2: drive.upload stored f9",
        "- no external cc",
        "Never invent a value: leave a required parameter out instead of guessing it.",
        "PreviousResult{node,field}",
    ] {
        assert!(
            rendered.contains(fragment),
            "golden prompt lost {fragment:?}"
        );
    }
}

#[test]
fn golden_provenance_parse_and_reply() {
    use mm_tool_frame::resolver::{parse_provenance, ProvenanceKind};
    assert_eq!(parse_provenance("user"), Some(ProvenanceKind::UserRequest));
    assert_eq!(
        parse_provenance("default"),
        Some(ProvenanceKind::ExplicitDefault)
    );
    assert_eq!(
        parse_provenance("clarified"),
        Some(ProvenanceKind::UserClarification)
    );
    assert_eq!(
        parse_provenance("step1:results[0].id"),
        Some(ProvenanceKind::PreviousResult {
            node: 1,
            field: "results[0].id".into()
        })
    );
    assert_eq!(parse_provenance("bogus"), None);
    assert_eq!(parse_provenance("step:field"), None);

    let prompt = ResolverPrompt {
        tool: "mail.send".into(),
        parameters: String::new(),
        request: String::new(),
        predecessors: vec![],
        constraints: vec![],
    };
    let reply = serde_json::json!({
        "to": {"value": "boss@example.com", "provenance": "user"},
        "attachment": {"value": "f9", "provenance": "step2:file_id"},
    });
    let args = prompt.parse_reply(&reply).expect("valid reply parses");
    assert_eq!(args.len(), 2);
    let missing = serde_json::json!({"to": {"value": "x"}});
    assert!(prompt.parse_reply(&missing).is_err());
}

#[test]
fn golden_tool_result_statuses() {
    // Golden ToolResult shapes for each envelope status path.
    let ok = mm_tool_frame::executor::ToolResponse {
        status: 0,
        body: serde_json::json!({"sent": "m2"}),
        summary: "sent".into(),
    };
    insta::assert_json_snapshot!(ok, @r###"
    {
      "status": 0,
      "body": {
        "sent": "m2"
      },
      "summary": "sent"
    }
    "###);
    let failed = mm_tool_frame::executor::ToolResponse {
        status: 1,
        body: serde_json::json!({"error": "mailbox full"}),
        summary: "failed".into(),
    };
    assert_eq!(failed.status, 1);
}
