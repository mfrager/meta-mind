//! Shared P3 fixtures: ToolFace-admitted schemas, fake routes, helpers.

// Included in every P3 test binary; not every binary uses every helper.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Arc;

use mm_tool_frame::{
    executor::ToolResponse,
    schema::{ExecutionPolicy, ParamSpec, ParamType, SideEffects},
    FakeRoute, FakeToolServer, NativeExecutor, ToolImplementation, ToolResource, ToolSchema,
};

/// Admit a schema through the ToolFace loader (panics when inadmissible).
pub fn admit(schema: ToolSchema) -> ToolSchema {
    mm_tool_frame::schema::load_toolface(schema).expect("fixture schema must be admissible")
}

fn param(name: &str, param_type: ParamType, required: bool, description: &str) -> ParamSpec {
    ParamSpec {
        name: name.into(),
        param_type,
        required,
        description: description.into(),
        // ToolFace: an optional parameter is omissible only with a default.
        default: (!required).then_some(serde_json::Value::Null),
        enum_values: None,
        format: None,
        minimum: None,
        maximum: None,
        units: None,
    }
}

/// `mail.search` fixture: nested results for step-2 binding.
pub fn mail_search_schema() -> ToolSchema {
    admit(ToolSchema {
        name: "mail.search".into(),
        description: "Searches mail by sender and subject.".into(),
        parameters: vec![
            param(
                "from",
                ParamType::String,
                true,
                "Sender substring to match.",
            ),
            param(
                "subject_contains",
                ParamType::String,
                false,
                "Subject substring filter.",
            ),
        ],
        returns: "A list of messages with id and subject.".into(),
        side_effects: SideEffects::None,
        example: serde_json::json!({"from": "acme"}),
    })
}

/// `mail.get_attachment` fixture: takes a nested field from step 1.
pub fn mail_get_schema() -> ToolSchema {
    admit(ToolSchema {
        name: "mail.get_attachment".into(),
        description: "Fetches the attachment of one message.".into(),
        parameters: vec![
            param(
                "message_id",
                ParamType::String,
                true,
                "Message id from search.",
            ),
            param(
                "name_contains",
                ParamType::String,
                false,
                "Attachment name filter.",
            ),
        ],
        returns: "The attachment artifact reference.".into(),
        side_effects: SideEffects::None,
        example: serde_json::json!({"message_id": "m1"}),
    })
}

/// `drive.upload` fixture.
pub fn drive_upload_schema() -> ToolSchema {
    admit(ToolSchema {
        name: "drive.upload".into(),
        description: "Uploads a file into a folder.".into(),
        parameters: vec![
            param("path", ParamType::String, true, "Local artifact path."),
            param(
                "folder",
                ParamType::String,
                true,
                "Destination folder name.",
            ),
        ],
        returns: "The uploaded file id.".into(),
        side_effects: SideEffects::Idempotent,
        example: serde_json::json!({"path": "/tmp/a.pdf", "folder": "invoices"}),
    })
}

/// `mail.send` fixture: `to` is required with email format.
pub fn mail_send_schema() -> ToolSchema {
    let mut schema = ToolSchema {
        name: "mail.send".into(),
        description: "Sends one email with an optional attachment.".into(),
        parameters: vec![
            ParamSpec {
                format: Some("email".into()),
                ..param("to", ParamType::String, true, "Recipient email address.")
            },
            param(
                "attachment",
                ParamType::String,
                false,
                "Attachment file id.",
            ),
        ],
        returns: "The sent message id.".into(),
        side_effects: SideEffects::ExternalCommunication,
        example: serde_json::json!({"to": "boss@example.com"}),
    };
    // `attachment` is optional: give it a default so the rule holds.
    schema.parameters[1].required = false;
    schema.parameters[1].default = Some(serde_json::Value::Null);
    admit(schema)
}

/// `verify.check` fixture: final verification step.
pub fn verify_check_schema() -> ToolSchema {
    admit(ToolSchema {
        name: "verify.check".into(),
        description: "Runs one named check and reports pass or fail.".into(),
        parameters: vec![param(
            "check",
            ParamType::String,
            true,
            "Check name to run.",
        )],
        returns: "The check verdict.".into(),
        side_effects: SideEffects::None,
        example: serde_json::json!({"check": "inbox-zero"}),
    })
}

/// Schemas keyed by tool with (schema, version, endpoint) for the orchestrator.
pub fn schema_table() -> HashMap<String, (ToolSchema, String, String)> {
    [
        mail_search_schema(),
        mail_get_schema(),
        drive_upload_schema(),
        mail_send_schema(),
        verify_check_schema(),
    ]
    .into_iter()
    .map(|schema| {
        let endpoint = format!("fake://{}", schema.name);
        (schema.name.clone(), (schema, "1.0.0".into(), endpoint))
    })
    .collect()
}

/// Fake server scripted for the 5-step nested flow.
pub fn nested_server() -> Arc<FakeToolServer> {
    let server = Arc::new(FakeToolServer::new());
    server.route(
        "mail.search",
        FakeRoute {
            match_body: String::new(),
            status: 0,
            body: serde_json::json!({"results": [{"id": "m1", "subject": "March invoice"}]}),
        },
    );
    server.route(
        "mail.get_attachment",
        FakeRoute {
            match_body: "m1".into(),
            status: 0,
            body: serde_json::json!({"artifact": "a.pdf", "source_id": "m1"}),
        },
    );
    server.route(
        "drive.upload",
        FakeRoute {
            match_body: String::new(),
            status: 0,
            body: serde_json::json!({"file_id": "f9"}),
        },
    );
    server.route(
        "mail.send",
        FakeRoute {
            match_body: String::new(),
            status: 0,
            body: serde_json::json!({"sent": "m2"}),
        },
    );
    server.route(
        "verify.check",
        FakeRoute {
            match_body: String::new(),
            status: 0,
            body: serde_json::json!({"verdict": "pass"}),
        },
    );
    server
}

/// Native echo executor for unit-level tests.
pub fn echo_executor() -> NativeExecutor {
    let mut executor = NativeExecutor::new();
    executor.register("echo", |args| ToolResponse {
        status: 0,
        body: args.clone(),
        summary: "echoed".into(),
    });
    executor
}

/// Build a `ToolResource` (schema + implementation + policy).
pub fn resource(schema: ToolSchema, implementation: ToolImplementation) -> ToolResource {
    ToolResource {
        schema,
        implementation,
        execution_policy: ExecutionPolicy::default(),
    }
}
